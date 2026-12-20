//! 调用系统信任策略验证已限定路径、类型和链接数的 Windows 官方程序。

use std::path::Path;
use xingmang_tool_planner::Tool;

const INVALID_SIGNATURE: &str = "原生 CLI 没有有效的 Authenticode 签名";
const WRONG_PUBLISHER: &str = "原生 CLI 数字签名发布者与官方发布者不一致";

#[derive(Default)]
struct Signer {
    cn: String,
    organization: String,
    locality: String,
    state: String,
    country: String,
    issuer_cn: String,
    issuer_organization: String,
    subject: Option<String>,
}

impl Signer {
    fn subject_is(&self, name: &str) -> bool {
        self.cn.eq_ignore_ascii_case(name) || self.organization.eq_ignore_ascii_case(name)
    }

    fn issuer_is(&self, cn: &str, organization: &str) -> bool {
        self.issuer_cn.eq_ignore_ascii_case(cn)
            && self.issuer_organization.eq_ignore_ascii_case(organization)
    }

    fn matches(&self, tool: Tool) -> bool {
        match tool {
            Tool::Claude => self.subject_is("Anthropic, PBC"),
            Tool::Codex => self.subject_is("OpenAI OpCo, LLC"),
            Tool::AntigravityCli => {
                self.cn.eq_ignore_ascii_case("Google LLC")
                    && self.organization.eq_ignore_ascii_case("Google LLC")
                    && self.locality.eq_ignore_ascii_case("Mountain View")
                    && self.state.eq_ignore_ascii_case("California")
                    && self.country.eq_ignore_ascii_case("US")
                    && self.issuer_is(
                        "DigiCert Trusted G4 Code Signing RSA4096 SHA384 2021 CA1",
                        "DigiCert, Inc.",
                    )
            }
            Tool::Grok => {
                (self.subject_is("X.AI LLC")
                    && self.issuer_is("SSL.com EV Code Signing Intermediate CA RSA R3", "SSL Corp"))
                    || (self.cn.eq_ignore_ascii_case("X Corp.")
                        && self.organization.eq_ignore_ascii_case("X Corp.")
                        && self.locality.eq_ignore_ascii_case("Bastrop")
                        && self.state.eq_ignore_ascii_case("Texas")
                        && self.country.eq_ignore_ascii_case("US")
                        && self.issuer_is(
                            "GlobalSign GCC R45 CodeSigning CA 2020",
                            "GlobalSign nv-sa",
                        ))
            }
            _ => false,
        }
    }
}

pub(super) fn verify_node(path: &Path) -> Result<(), &'static str> {
    let signer = authenticode::verified_signer(path).ok_or(INVALID_SIGNATURE)?;
    if signer.cn == "OpenJS Foundation" && signer.organization == "OpenJS Foundation" {
        Ok(())
    } else {
        Err(WRONG_PUBLISHER)
    }
}

pub(super) fn verify(path: &Path, tool: Tool) -> Result<(), &'static str> {
    let signer = authenticode::verified_signer(path).ok_or(INVALID_SIGNATURE)?;
    if signer.matches(tool) {
        Ok(())
    } else {
        Err(WRONG_PUBLISHER)
    }
}

mod desktop;
mod win_google;
pub use desktop::{WindowsPayload, inspect_windows_package};
pub use win_google::{GoogleDesktopProbe, probe_google_desktop};

#[allow(unsafe_code)]
mod authenticode {
    use super::Signer;
    use std::fs::OpenOptions;
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use std::path::Path;
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Security::Cryptography::{
        CERT_NAME_ATTR_TYPE, CERT_NAME_ISSUER_FLAG, CERT_NAME_STR_REVERSE_FLAG, CERT_X500_NAME_STR,
        CRYPT_INTEGER_BLOB, CertGetNameStringW, CertNameToStrW, CertStrToNameW, X509_ASN_ENCODING,
        szOID_COMMON_NAME, szOID_COUNTRY_NAME, szOID_LOCALITY_NAME, szOID_ORGANIZATION_NAME,
        szOID_STATE_OR_PROVINCE_NAME,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_DISABLE_MD2_MD4,
        WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    };
    use windows_sys::core::{GUID, PCSTR};

    const FORMAT: u32 = CERT_X500_NAME_STR | CERT_NAME_STR_REVERSE_FLAG;

    fn rendered(name: &CRYPT_INTEGER_BLOB) -> Option<String> {
        let mut buf = [0u16; 4097];
        // SAFETY: name is backed by the active provider or our local DER array.
        // The API returns a UTF-16 count including the terminator.
        let n = unsafe {
            CertNameToStrW(
                X509_ASN_ENCODING,
                name,
                FORMAT,
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        } as usize;
        if n < 2 || n >= buf.len() || buf[n - 1] != 0 || buf[..n - 1].contains(&0) {
            return None;
        }
        String::from_utf16(&buf[..n - 1]).ok()
    }

    pub(super) fn canonical(name: &str) -> Option<String> {
        if name.is_empty() || name.len() > 4096 || name.chars().any(char::is_control) {
            return None;
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut der = [0u8; 16384];
        let mut size = der.len() as u32;
        // SAFETY: wide is NUL terminated, reserved and error outputs are unused.
        // DER storage lives through the formatting call.
        let ok = unsafe {
            CertStrToNameW(
                X509_ASN_ENCODING,
                wide.as_ptr(),
                FORMAT,
                ptr::null(),
                der.as_mut_ptr(),
                &mut size,
                ptr::null_mut(),
            )
        };
        if ok == 0 || size == 0 || size as usize > der.len() {
            return None;
        }
        rendered(&CRYPT_INTEGER_BLOB {
            cbData: size,
            pbData: der.as_mut_ptr(),
        })
    }

    pub(super) fn verified_signer(path: &Path) -> Option<Signer> {
        if !path.is_absolute() {
            return None;
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return None;
        }
        wide.push(0);

        // 验证期间只允许共享读，文件句柄、路径和 WinTrust 的输入都活到 CLOSE 之后。
        const FILE_SHARE_READ: u32 = 1;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .ok()?;
        let mut info = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: wide.as_ptr(),
            hFile: file.as_raw_handle(),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL
                | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
                | WTD_DISABLE_MD2_MD4,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;

        struct State<'a> {
            data: &'a mut WINTRUST_DATA,
            action: &'a mut GUID,
        }
        impl State<'_> {
            fn invoke(&mut self) -> i32 {
                // SAFETY: 两次调用共用上述完整初始化的输入，文件和地址在此期间均有效。
                unsafe {
                    WinVerifyTrust(
                        INVALID_HANDLE_VALUE,
                        self.action,
                        ptr::from_mut(self.data).cast(),
                    )
                }
            }
        }
        impl Drop for State<'_> {
            fn drop(&mut self) {
                self.data.dwStateAction = WTD_STATEACTION_CLOSE;
                self.invoke();
            }
        }
        let mut state = State {
            data: &mut data,
            action: &mut action,
        };
        // WinVerifyTrust 返回 LONG，只有零表示成功。失败也必须配对 CLOSE。
        if state.invoke() != 0 || state.data.hWVTStateData.is_null() {
            return None;
        }

        // SAFETY: 只借用成功状态持有的主签名者叶证书，逐级检查指针和错误。
        // 不查找时间戳副签名，也不重新打开文件解析另一份签名。所有借用在 CLOSE 前结束。
        let cert = unsafe {
            let provider = WTHelperProvDataFromStateData(state.data.hWVTStateData);
            if provider.as_ref()?.dwError != 0 {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if signer.as_ref()?.dwError != 0 {
                return None;
            }
            let leaf = WTHelperGetProvCertFromChain(signer, 0).as_ref()?;
            if leaf.dwError != 0 {
                return None;
            }
            leaf.pCert.as_ref()?
        };
        if cert.pCertInfo.is_null() {
            return None;
        }

        // 按 OID 读取单个完整属性，避免把带逗号的组织名称拆开或把 OU 当作 O。
        let attribute = |oid: PCSTR, flags: u32| -> Option<String> {
            let mut buf = [0u16; 256];
            // SAFETY: oid 仅取下列静态 NUL 结尾的常量，证书由 state 持有。
            // 缓冲区容量以 UTF-16 码元传入，返回长度含末尾 NUL。
            let count = unsafe {
                CertGetNameStringW(
                    cert,
                    CERT_NAME_ATTR_TYPE,
                    flags,
                    oid.cast(),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            } as usize;
            if count == 0 || count >= buf.len() || buf[count - 1] != 0 {
                return None;
            }
            let value = &buf[..count - 1];
            if value.contains(&0) {
                return None;
            }
            String::from_utf16(value).ok()
        };
        Some(Signer {
            cn: attribute(szOID_COMMON_NAME, 0)?,
            organization: attribute(szOID_ORGANIZATION_NAME, 0)?,
            locality: attribute(szOID_LOCALITY_NAME, 0)?,
            state: attribute(szOID_STATE_OR_PROVINCE_NAME, 0)?,
            country: attribute(szOID_COUNTRY_NAME, 0)?,
            issuer_cn: attribute(szOID_COMMON_NAME, CERT_NAME_ISSUER_FLAG)?,
            issuer_organization: attribute(szOID_ORGANIZATION_NAME, CERT_NAME_ISSUER_FLAG)?,
            // SAFETY: the provider's verified signer certificate is still held by state.
            subject: rendered(unsafe { &(*cert.pCertInfo).Subject }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_and_codex_require_an_exact_cn_or_organization() {
        for (tool, other, name) in [
            (Tool::Claude, Tool::Codex, "Anthropic, PBC"),
            (Tool::Codex, Tool::Claude, "OpenAI OpCo, LLC"),
        ] {
            let mut signer = Signer {
                cn: name.to_ascii_uppercase(),
                ..Default::default()
            };
            assert!(signer.matches(tool));
            assert!(!signer.matches(other));
            signer.cn = format!("{name} Test");
            signer.organization = format!("OU={name}");
            assert!(!signer.matches(tool));
            signer.organization = name.into();
            assert!(signer.matches(tool));
        }
    }

    #[test]
    fn grok_requires_the_issuer_paired_with_each_subject() {
        let mut old = Signer {
            organization: "X.AI LLC".into(),
            issuer_cn: "SSL.com EV Code Signing Intermediate CA RSA R3".into(),
            issuer_organization: "SSL Corp".into(),
            ..Default::default()
        };
        let mut current = Signer {
            cn: "X Corp.".into(),
            organization: "X Corp.".into(),
            locality: "Bastrop".into(),
            state: "Texas".into(),
            country: "US".into(),
            issuer_cn: "GlobalSign GCC R45 CodeSigning CA 2020".into(),
            issuer_organization: "GlobalSign nv-sa".into(),
            subject: None,
        };
        assert!(old.matches(Tool::Grok));
        assert!(current.matches(Tool::Grok));
        std::mem::swap(&mut old.issuer_cn, &mut current.issuer_cn);
        std::mem::swap(
            &mut old.issuer_organization,
            &mut current.issuer_organization,
        );
        assert!(!old.matches(Tool::Grok));
        assert!(!current.matches(Tool::Grok));
        std::mem::swap(&mut old.issuer_cn, &mut current.issuer_cn);
        std::mem::swap(
            &mut old.issuer_organization,
            &mut current.issuer_organization,
        );
        old.issuer_organization.clear();
        assert!(!old.matches(Tool::Grok));
        current.locality.clear();
        assert!(!current.matches(Tool::Grok));
    }

    #[test]
    fn missing_file_fails_without_disclosing_its_path() {
        let missing = std::env::temp_dir().join(format!(
            "xingmang-missing-signer-{}.exe",
            std::process::id()
        ));
        assert_eq!(verify(&missing, Tool::Codex), Err(INVALID_SIGNATURE));
    }
}
