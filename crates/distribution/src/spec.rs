//! Static release provenance. All archive names and checksums are fixed at
//! build time. The offline picker accepts only these exact bytes.
use crate::{Result, Tool};
use xingmang_install_core::ExactVersion;
mod unix;

pub(super) struct Spec {
    pub tool: Tool,
    pub package: String,
    pub version: String,
    pub package_version: String,
    pub os: &'static str,
    pub cpu: &'static str,
    pub target: &'static str,
    pub url: &'static str,
    pub integrity: &'static str,
    pub bytes: u64,
    pub expanded: u64,
    pub tree: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub version: String,
    pub origin: &'static str,
    pub required_bytes: u64,
    pub bytes: u64,
    pub package: String,
    pub archive: String,
    pub npm_sources: bool,
    pub managed_npm: bool,
}

/// Alternate stays explicit. A newer validated build must not silently
/// replace the product recommendation or be silently downgraded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    #[default]
    Recommended,
    Alternate,
}

pub fn package(tool: Tool) -> Result<Package> {
    package_for(tool, Channel::Recommended)
}

pub fn package_for(tool: Tool, channel: Channel) -> Result<Package> {
    let spec = Spec::selected(tool, channel)?;
    Ok(Package {
        origin: spec.origin(),
        npm_sources: !spec.standalone(),
        managed_npm: spec.supports_managed_npm(),
        required_bytes: super::space::required(&spec),
        version: spec.version,
        bytes: spec.bytes,
        package: spec.package,
        archive: spec
            .url
            .rsplit('/')
            .next()
            .expect("archive filename")
            .to_owned(),
    })
}

impl Spec {
    pub(super) fn parent_integrity(&self) -> Option<&'static str> {
        match (self.tool, self.version.as_str()) {
            (Tool::Claude, "2.1.347") => Some(
                "sha512-+0F1CvWmu5Rdo3tQdp7VdIOksVmgmFeUYgQwncRtxwmFfJ6ZzNaajEw738TXZyKoLzC8BimuZYYqN7JGIpyOGw==",
            ),
            (Tool::Codex, "0.177.4") => Some(
                "sha512-lfogbYX9uDPAxBbIsVx1RbkYqwmi3Ir8EtY5O/yc3C2/lw0wFT91gNxh52Pv3jAymVjG67t5xByWEms3IX7rpw==",
            ),
            (Tool::Grok, "1.0.112") if !self.standalone() => Some(
                "sha512-ziGOgfK/LPzKgSioW80CPm+UKvejNabcwggHkNcZ4sS+afxjRzEvKyQEdSu4dgGGB/rxuBUY9twxdYzRc2Lw2A==",
            ),
            (Tool::Claude, "2.1.353") => Some(
                "sha512-bBT0iIYSrKzLLmCLj/dDVHGgTuofL7E5jlVm3agjgkTiMK+BXxnlWgHzt17rBNyaGyivaQWBLTGEStTWiYEEtw==",
            ),
            (Tool::Codex, "0.179.0") => Some(
                "sha512-lLH1ba5CW1xIqlyMLUttVB/zL+TZ+z+2BpBIJ0aczOooIhiNA+XgDpPiG9PMh4XwKAxFBwl5bPeyoiICYVRtgA==",
            ),
            _ => None,
        }
    }

    pub fn standalone(&self) -> bool {
        self.tool == Tool::AntigravityCli || (self.tool == Tool::Grok && self.os == "win32")
    }

    pub fn supports_managed_npm(&self) -> bool {
        self.os == "win32" && self.cpu == "x64" && matches!(self.tool, Tool::Claude | Tool::Codex)
    }

    pub fn limit(&self) -> u64 {
        if self.tool == Tool::AntigravityCli {
            512 * 1024 * 1024
        } else {
            256 * 1024 * 1024
        }
    }
    pub fn origin(&self) -> &'static str {
        match self.tool {
            Tool::Grok if self.standalone() => "x.ai",
            Tool::AntigravityCli => "storage.googleapis.com",
            _ => "registry.npmjs.org",
        }
    }
    pub fn current(tool: Tool) -> Result<Self> {
        Self::for_platform(tool, std::env::consts::OS, std::env::consts::ARCH)
    }

    pub(super) fn for_platform(tool: Tool, platform: &str, arch: &str) -> Result<Self> {
        Self::target_spec(tool, platform, arch, Channel::Recommended)
    }

    pub fn selected(tool: Tool, channel: Channel) -> Result<Self> {
        Self::target_spec(tool, std::env::consts::OS, std::env::consts::ARCH, channel)
    }

    pub(super) fn target_spec(
        tool: Tool,
        platform: &str,
        arch: &str,
        channel: Channel,
    ) -> Result<Self> {
        if matches!(platform, "macos" | "linux") && channel == Channel::Recommended {
            return unix::resolve(tool, platform, arch);
        }
        if (platform, arch) != ("windows", "x86_64") {
            return Err("当前平台的独立安装包还在核对，仍可试用配置。");
        }
        let (package, version, package_version, url, integrity, bytes, tree) = match tool {
            Tool::Claude if channel == Channel::Alternate => (
                "@anthropic-ai/claude-code-win32-x64",
                "2.1.353",
                "2.1.353",
                "https://registry.npmjs.org/@anthropic-ai/claude-code-win32-x64/-/claude-code-win32-x64-2.1.353.tgz",
                "sha512-vEibuwX/lH9VOGT/A4mOSTAlNSKeduY9o0vIQSnFCKbc38Gcrs6hbIuuUKfdAllH8Me6nfO2/s/+dxrBfCM8Sg==",
                167572197,
                "w7wkYlCiwdojWu5SzZ3JSjnZBRHbIul/IQu3bgbvD1U=",
            ),
            Tool::Codex if channel == Channel::Alternate => (
                "@openai/codex",
                "0.179.0",
                "0.179.0-win32-x64",
                "https://registry.npmjs.org/@openai/codex/-/codex-0.179.0-win32-x64.tgz",
                "sha512-+5PWoSzczP4pq5IiBTSSyQme0kbpYBRYqKbpZ8lxkH3InEa93WlHhYEAJ/yWem1zE2/YboHeF4hgoSC8Aj+mdg==",
                171569812,
                "Wm9oKn61C++9So1OkI2JggVvSjgVS0wQuOlmlxetcDw=",
            ),
            Tool::Grok if channel == Channel::Alternate => (
                "Grok CLI",
                "1.0.116",
                "1.0.116",
                "https://x.ai/cli/grok-1.0.116-windows-x86_64.exe",
                "sha512-NvQfiiWGArA8uODYpOEq05KglZjB0UtR+WUyvIZ/Z2MZbotQu0uLMhAyqUPClZs7d+7xAYWHNG5CjjvbZWDCBw==",
                196649616,
                "3o0UctuIi4cxfh51hXjUp0sA/eYXRyQB1eCsX4wX/K8=",
            ),
            Tool::Claude => (
                "@anthropic-ai/claude-code-win32-x64",
                "2.1.347",
                "2.1.347",
                "https://registry.npmjs.org/@anthropic-ai/claude-code-win32-x64/-/claude-code-win32-x64-2.1.347.tgz",
                "sha512-vzXroKHb0puGbXM+di816WKxdRh307fgvvjmxJKVCR31XqQkgHBW4wSZHAdmRS7nMta+VpZT68+aNmbwk72a8g==",
                161215281,
                "fXFSGvzGn6oYNzXqh812eZxw6XfP8XR6UkAnVeziB74=",
            ),
            Tool::Codex => (
                "@openai/codex",
                "0.177.4",
                "0.177.4-win32-x64",
                "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-win32-x64.tgz",
                "sha512-DYswDG//5F6E1/a5g16ymZV5lx5/zdhiY0tIMGqj2mYOD2/LO3/ymubqjP/HFdMfYv3Lx30mYrz8Fx/YscL+dg==",
                165918406,
                "T0/khU4RcqFbwIFsYNWX0yu0HHoITEUD613XQ7iexNA=",
            ),
            Tool::Grok => (
                "Grok CLI",
                "1.0.112",
                "1.0.112",
                "https://x.ai/cli/grok-1.0.112-windows-x86_64.exe",
                "sha512-itMZxFrJzptiXyQ+h6SYbsTZXF2hh+YHlr/la7OZS3So5CAUYKVC5wr+m3Tt+LhAVUQIrNfzMcnO7805kZA/Tg==",
                191944336,
                "xah/f0RmZn0WBlaYWKsH5G1xnsWIH5kpe5V97mvRSyk=",
            ),
            Tool::AntigravityCli => (
                "Antigravity CLI",
                "1.6.1",
                "1.6.1",
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.1-5833254750781440/windows-x64/cli_windows_x64.exe",
                "sha512-G8fUbaE6McNSCxCLMUCSdEA6jctUJmzXLoPnQV1YA9JUI2ThiA8N21GqjeU3pumJvE8CZahUwSfj7y1c+jHEEA==",
                325098784,
                "5NAR84+kY0jFsRDRilMvm4mt0w+QBAG8dx0luCsF83g=",
            ),
            _ => return Err("此工具没有可用的独立命令行安装包。"),
        };
        if ExactVersion::parse(version).is_none() {
            return Err("安装包信息有误。");
        }
        Ok(Self {
            tool,
            package: package.to_owned(),
            version: version.to_owned(),
            package_version: package_version.to_owned(),
            os: "win32",
            cpu: "x64",
            target: "x86_64-pc-windows-msvc",
            url,
            integrity,
            bytes,
            expanded: match (tool, channel) {
                (Tool::Claude, Channel::Recommended) => 315_127_001,
                (Tool::Claude, Channel::Alternate) => 326_469_337,
                (Tool::Codex, Channel::Recommended) => 492_126_847,
                (Tool::Codex, Channel::Alternate) => 508_839_543,
                _ => bytes,
            },
            tree,
        })
    }

    pub fn id(&self) -> &'static str {
        match self.tool {
            Tool::Claude => "claude",
            Tool::Codex => "codex",
            Tool::Grok => "grok",
            Tool::AntigravityCli => "agy",
            _ => unreachable!("unsupported tool"),
        }
    }

    pub fn entry(&self) -> String {
        let exe = if self.os == "win32" { ".exe" } else { "" };
        match self.tool {
            Tool::Claude => format!("claude{exe}"),
            Tool::Codex => format!("vendor/{}/bin/codex{exe}", self.target),
            Tool::Grok if self.standalone() => "grok.exe".into(),
            Tool::AntigravityCli => format!("agy{exe}"),
            Tool::Grok => format!("bin/grok{exe}"),
            _ => unreachable!("unsupported tool"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    #[test]
    fn catalog_pins_complete_version_platform_and_exact_artifact() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
            let spec = Spec::for_platform(tool, "windows", "x86_64").unwrap();
            if tool == Tool::AntigravityCli {
                assert_eq!(
                    spec.url,
                    format!(
                        "https://storage.googleapis.com/antigravity-public/antigravity-cli/{}-5833254750781440/windows-x64/cli_windows_x64.exe",
                        spec.version
                    )
                );
            } else if spec.standalone() {
                assert_eq!(
                    spec.url,
                    format!("https://x.ai/cli/grok-{}-windows-x86_64.exe", spec.version)
                );
            } else {
                assert_eq!(
                    spec.url,
                    format!(
                        "https://registry.npmjs.org/{}/-/{}-{}.tgz",
                        spec.package,
                        spec.package.split('/').next_back().unwrap(),
                        spec.package_version
                    )
                );
            }
            assert!(spec.entry().ends_with(&format!("{}.exe", spec.id())));
            assert_eq!(
                STANDARD
                    .decode(spec.integrity.strip_prefix("sha512-").unwrap())
                    .unwrap()
                    .len(),
                64
            );
            assert!(spec.bytes <= spec.limit());
        }
        assert!(Spec::for_platform(Tool::CodexDesktop, "windows", "x86_64").is_err());
        assert!(Spec::for_platform(Tool::Claude, "windows", "x86").is_err());
    }
}
