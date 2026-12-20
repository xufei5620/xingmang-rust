//! Current-user Windows packages. Probing MSIX registration never launches an app.
//! An inventory version cannot authorize a deployment.
use xingmang_tool_planner::Tool;
#[cfg(any(windows, test))]
pub(crate) mod google_add;
#[cfg(any(windows, test))]
pub(crate) mod msix_add;

/// Only a complete, empty query of every applicable family means absence.
/// Callers must keep independent evidence if this probe returns an error.
#[cfg(windows)]
pub fn probe(tool: Tool) -> Result<Option<String>, &'static str> {
    // GPUI workers may already have a different COM apartment. Keep every
    // WinRT object on a short-lived, dedicated thread and return only a version.
    let arch = hardware_arch()?;
    std::thread::Builder::new()
        .name("desktop-inventory".into())
        .spawn(move || {
            native::with_runtime(|| {
                policy::select(tool, arch, |family| {
                    native::query(family).map_err(|_| policy::UNKNOWN)
                })
            })
        })
        .map_err(|_| policy::UNKNOWN)?
        .join()
        .map_err(|_| policy::UNKNOWN)?
}

#[cfg(not(windows))]
pub fn probe(_tool: Tool) -> Result<Option<String>, &'static str> {
    Err("仅 Windows 支持查询当前用户的应用包。")
}

#[cfg(any(windows, test))]
mod policy {
    use super::Tool;
    use xingmang_distribution::desktop_sources::{Identity, Target, publisher_id};

    pub(super) const UNKNOWN: &str = "无法确认当前 Windows 用户的应用包信息，请稍后重新检测。";
    const UNSUPPORTED: &str = "此工具或系统架构不支持 Windows 应用包检测。";

    pub(super) struct Registration {
        pub name: String,
        pub family: String,
        pub publisher: String,
        pub publisher_id: String,
        pub architecture: &'static str,
        pub version: [u16; 4],
        pub full_name: String,
        pub installed_path: String,
        pub signed: bool,
        pub ready: bool,
    }

    fn dotted([major, minor, build, revision]: [u16; 4]) -> String {
        format!("{major}.{minor}.{build}.{revision}")
    }

    // Use only the registration's path string. The launch/install host must
    // separately verify file identity and reparse points before using a path.
    fn registered_location(path: &str, full_name: &str) -> bool {
        let Some((root, directory)) = path.rsplit_once('\\') else {
            return false;
        };
        let Some((drive, parent)) = root.split_once(':') else {
            return false;
        };
        drive.len() == 1
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && (parent.eq_ignore_ascii_case(r"\Program Files\WindowsApps")
                || parent.eq_ignore_ascii_case(r"\WindowsApps"))
            && directory.eq_ignore_ascii_case(full_name)
    }

    impl Registration {
        fn matches(&self, target: Target, name: &str, family: &str) -> bool {
            if !self.ready
                || !self.signed
                || self.name != name
                || self.family != family
                || self.publisher.is_empty()
                || self.publisher.len() > 4096
                || self.publisher_id != publisher_id(&self.publisher)
                || format!("{name}_{}", self.publisher_id) != family
                || self.version == [0; 4]
            {
                return false;
            }
            let native = self.architecture == target.architecture();
            let trusted = match target.identity() {
                Identity::CodexMsix { publisher, .. } => {
                    self.publisher == publisher && (native || self.architecture == "neutral")
                }
                Identity::ClaudeMsix { signer, .. } => {
                    // The pinned publisher ID above binds the entire subject.
                    let subject = format!(", {}, ", self.publisher);
                    native
                        && ["CN", "O"]
                            .iter()
                            .any(|key| subject.contains(&format!(", {key}=\"{signer}\", ")))
                }
                _ => false,
            };
            trusted
                && self.full_name
                    == format!(
                        "{name}_{}_{}__{}",
                        dotted(self.version),
                        self.architecture,
                        self.publisher_id
                    )
                && registered_location(&self.installed_path, &self.full_name)
        }
    }

    pub(super) fn select(
        tool: Tool,
        arch: &str,
        mut query: impl FnMut(&str) -> Result<Vec<Registration>, &'static str>,
    ) -> Result<Option<String>, &'static str> {
        let target = Target::new(tool, "windows", arch).ok_or(UNSUPPORTED)?;
        let (name, publisher, beta) = match target.identity() {
            Identity::CodexMsix { name, publisher } => {
                (name, publisher_id(publisher), Some("OpenAI.CodexBeta"))
            }
            Identity::ClaudeMsix {
                name, publisher_id, ..
            } => (name, publisher_id.to_owned(), None),
            _ => return Err(UNSUPPORTED),
        };

        // A broken or unreadable stable registration must not be mistaken for
        // a beta-only installation. A healthy stable result needs no beta query.
        for name in [Some(name), beta].into_iter().flatten() {
            let family = format!("{name}_{publisher}");
            let mut latest = None;
            for package in query(&family)? {
                if !package.matches(target, name, &family) {
                    return Err(UNKNOWN);
                }
                latest = latest.max(Some(package.version));
            }
            if latest.is_some() {
                return Ok(latest.map(dotted));
            }
        }
        Ok(None)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn hardware_arch() -> Result<&'static str, &'static str> {
    use windows::Win32::System::{
        SystemInformation::{
            IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
        },
        Threading::{GetCurrentProcess, IsWow64Process2},
    };

    let mut process = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    // SAFETY: the current process pseudo-handle is borrowed, both output
    // pointers are distinct and live for this synchronous call. An emulated
    // x64 client on ARM64 must use the host machine, not the build target.
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)) }
        .map_err(|_| "无法确认 Windows 系统架构。")?;
    match native {
        IMAGE_FILE_MACHINE_AMD64 => Ok("x64"),
        IMAGE_FILE_MACHINE_ARM64 => Ok("arm64"),
        _ => Err("仅支持 x64 和 ARM64 的 Windows 系统。"),
    }
}

#[cfg(windows)]
mod native {
    use super::policy::Registration;
    use windows::{
        ApplicationModel::{Package, PackageSignatureKind},
        Management::Deployment::{PackageManager, PackageTypes},
        System::ProcessorArchitecture,
        Win32::Foundation::E_UNEXPECTED,
        core::{Error, HSTRING, Result},
    };

    #[allow(unsafe_code)]
    pub(super) fn with_runtime(
        f: impl FnOnce() -> std::result::Result<Option<String>, &'static str>,
    ) -> std::result::Result<Option<String>, &'static str> {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: this local guard lives on the creating thread and is
                // constructed once only after a successful RoInitialize call.
                unsafe { RoUninitialize() }
            }
        }
        // SAFETY: this dedicated thread uses the multithreaded apartment for
        // its entire WinRT lifetime. All projected interfaces drop inside f.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| super::policy::UNKNOWN)?;
        let _apartment = Apartment;
        f()
    }

    fn registration(package: Package) -> Result<Registration> {
        let id = package.Id()?;
        let version = id.Version()?;
        let status = package.Status()?;
        let architecture = match id.Architecture()? {
            ProcessorArchitecture::X64 => "x64",
            ProcessorArchitecture::Arm64 => "arm64",
            ProcessorArchitecture::Neutral => "neutral",
            _ => return Err(Error::from_hresult(E_UNEXPECTED)),
        };
        Ok(Registration {
            name: String::try_from(id.Name()?)?,
            family: String::try_from(id.FamilyName()?)?,
            publisher: String::try_from(id.Publisher()?)?,
            publisher_id: String::try_from(id.PublisherId()?)?,
            architecture,
            version: [
                version.Major,
                version.Minor,
                version.Build,
                version.Revision,
            ],
            full_name: String::try_from(id.FullName()?)?,
            installed_path: String::try_from(package.InstalledPath()?)?,
            signed: matches!(
                package.SignatureKind()?,
                PackageSignatureKind::Store
                    | PackageSignatureKind::Developer
                    | PackageSignatureKind::Enterprise
            ),
            ready: !package.IsDevelopmentMode()?
                && !package.IsStub()?
                && status.VerifyIsOK()?
                && !status.IsPartiallyStaged()?
                && !status.DeploymentInProgress()?
                && !status.Servicing()?,
        })
    }

    pub(super) fn query(family: &str) -> Result<Vec<Registration>> {
        // The empty SID on this overload always means the current user.
        // Main excludes resource packs, bundles, frameworks and optionals.
        let packages = PackageManager::new()?
            .FindPackagesByUserSecurityIdPackageFamilyNameWithPackageTypes(
                &HSTRING::new(),
                &HSTRING::from(family),
                PackageTypes::Main,
            )?;
        // The convenience Iterator cannot propagate HRESULTs. In particular,
        // a failed First/MoveNext must never turn into a clean empty result.
        let iter = packages.First()?;
        let mut entries = Vec::new();
        while iter.HasCurrent()? {
            if entries.len() == 64 {
                return Err(Error::from_hresult(E_UNEXPECTED));
            }
            entries.push(registration(iter.Current()?)?);
            iter.MoveNext()?;
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::Tool::{ClaudeDesktop, CodexDesktop};
    use super::policy::{Registration, UNKNOWN, select};

    const STABLE: &str = "OpenAI.Codex_2p2nqsd0c76g0";
    const BETA: &str = "OpenAI.CodexBeta_2p2nqsd0c76g0";
    const CLAUDE: &str = "Claude_pzs8sxrjxfjjc";
    const ANTHROPIC: &str = concat!(
        "CN=\"Anthropic, PBC\", O=\"Anthropic, PBC\", L=San Francisco, S=California, C=US, ",
        "SERIALNUMBER=4860621, OID.2.5.4.15=Private Organization, ",
        "OID.1.3.6.1.4.1.311.60.2.1.2=Delaware, OID.1.3.6.1.4.1.311.60.2.1.3=US"
    );

    fn app(family: &str, architecture: &'static str, build: u16) -> Registration {
        let (name, id) = family.split_once('_').unwrap();
        let full_name = format!("{name}_26.9.{build}.0_{architecture}__{id}");
        let publisher = if family == CLAUDE {
            ANTHROPIC
        } else {
            "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B"
        };
        Registration {
            name: name.to_owned(),
            family: family.to_owned(),
            publisher: publisher.to_owned(),
            publisher_id: id.to_owned(),
            architecture,
            version: [26, 9, build, 0],
            installed_path: format!(r"C:\Program Files\WindowsApps\{full_name}"),
            full_name,
            signed: true,
            ready: true,
        }
    }

    #[test]
    fn stable_wins_without_querying_beta_and_uses_numeric_version_order() {
        let found = select(CodexDesktop, "x86_64", |family| {
            assert_eq!(family, STABLE);
            Ok(vec![app(STABLE, "x64", 10), app(STABLE, "x64", 9)])
        });
        assert_eq!(found, Ok(Some("26.9.10.0".into())));
    }

    #[test]
    fn beta_is_considered_only_when_stable_is_confirmed_absent() {
        let mut queried = Vec::new();
        let found = select(CodexDesktop, "aarch64", |family| {
            queried.push(family.to_owned());
            match family {
                STABLE => Ok(vec![]),
                BETA => Ok(vec![app(BETA, "neutral", 3)]),
                _ => panic!("unexpected package family"),
            }
        });
        assert_eq!(queried, [STABLE, BETA]);
        assert_eq!(found, Ok(Some("26.9.3.0".into())));
    }

    #[test]
    fn empty_results_are_distinct_from_incomplete_queries_and_broken_packages() {
        assert_eq!(select(CodexDesktop, "x64", |_| Ok(vec![])), Ok(None));
        for failed in [STABLE, BETA] {
            let result = select(CodexDesktop, "x64", |family| {
                if family == failed {
                    return Err(UNKNOWN);
                }
                assert_eq!(family, STABLE);
                Ok(vec![])
            });
            assert_eq!(result, Err(UNKNOWN));
        }
        let corruptions: [fn(&mut Registration); 10] = [
            |r| r.signed = false,
            |r| r.ready = false,
            |r| r.name.push_str("Beta"),
            |r| r.family = BETA.into(),
            |r| r.publisher.push('X'),
            |r| r.publisher_id.clear(),
            |r| r.version = [0; 4],
            |r| r.full_name.push_str(".exe"),
            |r| r.installed_path = format!(r"\\server\WindowsApps\{}", r.full_name),
            |r| r.installed_path = format!(r"C:\Unexpected\WindowsApps\{}", r.full_name),
        ];
        for corrupt in corruptions {
            let result = select(CodexDesktop, "x64", |family| {
                assert_eq!(family, STABLE);
                let mut second = app(STABLE, "x64", 2);
                corrupt(&mut second);
                Ok(vec![app(STABLE, "x64", 1), second])
            });
            assert_eq!(result, Err(UNKNOWN));
        }
    }

    #[test]
    fn claude_requires_the_pinned_publisher_and_native_architecture() {
        let result = select(ClaudeDesktop, "arm64", |family| {
            assert_eq!(family, CLAUDE);
            Ok(vec![app(family, "arm64", 1)])
        });
        assert_eq!(result, Ok(Some("26.9.1.0".into())));
        for arch in ["neutral", "x64", "x86"] {
            assert_eq!(
                select(ClaudeDesktop, "arm64", |_| Ok(vec![app(CLAUDE, arch, 1)])),
                Err(UNKNOWN)
            );
        }
        let result = select(ClaudeDesktop, "x64", |_| {
            let mut impostor = app(CLAUDE, "x64", 3);
            impostor.publisher = ANTHROPIC.replace("C=US", "C=CA");
            Ok(vec![impostor])
        });
        assert_eq!(result, Err(UNKNOWN));
        assert_eq!(
            select(CodexDesktop, "arm64", |_| Ok(vec![app(STABLE, "x64", 1)])),
            Err(UNKNOWN)
        );
    }

    #[test]
    fn cli_and_unrelated_tools_cannot_trigger_a_package_query() {
        for tool in xingmang_tool_planner::TOOLS {
            if !matches!(tool, CodexDesktop | ClaudeDesktop) {
                assert!(select(tool, "x64", |_| panic!("unexpected query")).is_err());
            }
        }
        assert!(select(CodexDesktop, "x86", |_| panic!("unexpected query")).is_err());
    }
}
