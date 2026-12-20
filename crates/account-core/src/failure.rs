//! Only typed reasons cross this boundary. Service text can contain secrets.
use std::fmt;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Failure {
    Stale,
    Busy,
    WrongRealm,
    InvalidUsageFilter,
    InvalidIdentifier,
    MissingLogin,
    EmailOnly,
    SessionLost,
    AutoLoginFailed,
    UnknownAccount,
    Credentials,
    Restricted,
    RateLimited,
    Offline,
    Timeout,
    Dns,
    Network,
    AccountsFull,
    SessionLimit,
    IssuanceLimit,
    DiskFull,
    KeychainDenied,
    StorageUnavailable,
    WebsiteRequired,
    FactorExpired,
    InvalidFactor,
    InvalidBackup,
    IncorrectFactor,
    MailRejected,
    RegistrationNotReady,
    RegistrationClosed,
    RegistrationOnWebsite,
    UsernameTaken,
    EmailTaken,
    InvalidEmail,
    InvalidRecoveryEmail,
    Unknown,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Remedy {
    EditInput,
    RecoverOrSignIn,
    ContactSupport,
    Retry,
    RetryAfterSeconds(u32),
    AwaitConnection,
    OpenWebsite,
    ReopenAndAuthorize,
    FreeSpace,
    RemoveSavedAccount,
    SignInAgain,
    None,
}

impl Failure {
    pub fn remedy(self) -> Remedy {
        use Failure::*;
        match self {
            Stale | Busy => Remedy::None,
            WrongRealm | Restricted | StorageUnavailable | RegistrationClosed => {
                Remedy::ContactSupport
            }
            Credentials | EmailTaken => Remedy::RecoverOrSignIn,
            RateLimited => Remedy::RetryAfterSeconds(60),
            SessionLimit => Remedy::ContactSupport,
            IssuanceLimit => Remedy::Retry,
            Offline => Remedy::AwaitConnection,
            DiskFull => Remedy::FreeSpace,
            AccountsFull => Remedy::RemoveSavedAccount,
            KeychainDenied => Remedy::ReopenAndAuthorize,
            WebsiteRequired | RegistrationOnWebsite => Remedy::OpenWebsite,
            FactorExpired | SessionLost | UnknownAccount | AutoLoginFailed => Remedy::SignInAgain,
            Network | Timeout | Dns | RegistrationNotReady | Unknown => Remedy::Retry,
            UsernameTaken | InvalidUsageFilter | InvalidIdentifier | MissingLogin | EmailOnly
            | InvalidFactor | InvalidBackup | IncorrectFactor | InvalidEmail
            | InvalidRecoveryEmail | MailRejected => Remedy::EditInput,
        }
    }

    pub fn message(self) -> &'static str {
        use Failure::*;
        match self {
            Stale => "此操作已经失效",
            Busy => "正在处理，请稍候",
            WrongRealm => "此版本不支持该账号，请检查登录来源",
            InvalidUsageFilter => "筛选条件无效，请检查日期、编号和筛选类型",
            InvalidIdentifier => "账号格式不正确，请检查后重试",
            MissingLogin => "请输入账号和密码",
            EmailOnly => "历史账号请使用注册邮箱登录",
            SessionLost => "登录状态未能保持，请再次点击「登录」",
            AutoLoginFailed => "账号已创建，自动登录未完成，请输入密码继续",
            UnknownAccount => "找不到已保存的账号，请重新登录",
            Credentials => "账号或密码不正确，请检查后重试",
            Restricted => "该账号已受限，请联系客服",
            RateLimited => "请求过于频繁，请 1 分钟后重试",
            SessionLimit => {
                "已达到同时登录设备上限。请在已登录设备的账号安全中下线闲置设备，或联系客服。"
            }
            IssuanceLimit => "过去 24 小时的登录次数已达上限，请数小时后再试。",
            Offline => "网络未连接，请联网后重试",
            Timeout => "无法连接账号服务。如开启了加速器或代理软件，请先关闭，或切换网络后重试",
            Dns => "无法解析账号服务地址，请检查网络后重试",
            Network => "无法连接账号服务，请检查网络后重试",
            AccountsFull => {
                "本机保存的账号已满（最多 16 个）。请先在「切换账号」中移除一个不再使用的账号，再登录"
            }
            DiskFull => "系统盘空间不足，请清理后再登录",
            KeychainDenied => {
                "Mac 钥匙串未授权，已保存的账号不受影响。请重新打开星芒并允许钥匙串访问"
            }
            StorageUnavailable => "暂时无法读取本机登录信息，请重新打开星芒，仍有问题请联系客服",
            WebsiteRequired => "请前往账号官网完成验证或找回密码",
            FactorExpired => "验证已超时，请重新输入密码登录",
            InvalidFactor => "请输入验证器里的 6 位数字",
            InvalidBackup => "请输入备用码",
            IncorrectFactor => "验证码错误或已过期，请输入验证器中的最新验证码后重试",
            MailRejected => "验证码邮件发送失败，请更换常用邮箱后重试，仍有问题请联系客服",
            RegistrationNotReady => "注册服务尚未就绪，请稍候，或点击「重新读取」后再注册",
            RegistrationClosed => "目前暂未开放账号注册",
            RegistrationOnWebsite => "账号服务需要进行安全验证，请在浏览器中完成注册",
            UsernameTaken => "该用户名已被占用，请更换",
            EmailTaken => "该邮箱已被注册，请登录或找回密码",
            InvalidEmail => "请填写正确的邮箱",
            InvalidRecoveryEmail => "请填写注册邮箱",
            Unknown => "操作失败，请稍后重试",
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Failure {}
