use super::{TOOLS, Tool};

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix;
#[cfg(windows)]
mod windows;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Runtime {
    Node,
    Npm,
    Python,
    Git,
}

pub const RUNTIMES: [Runtime; 4] = [Runtime::Node, Runtime::Npm, Runtime::Python, Runtime::Git];

impl Runtime {
    pub fn title(self) -> &'static str {
        match self {
            Self::Node => "Node.js",
            Self::Npm => "npm",
            Self::Python => "Python",
            Self::Git => "Git",
        }
    }
}

/// 只表示在候选位置能否确认常规文件，不能据此判断安装、版本或可运行状态。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Evidence {
    Found,
    NotDetected,
    #[default]
    Unconfirmed,
}

impl Evidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Found => "发现入口",
            Self::NotDetected => "未检测到",
            Self::Unconfirmed => "未确认",
        }
    }
}

/// 快照不持有文件句柄、路径、环境变量或错误原文。
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Detection {
    tools: [Evidence; TOOLS.len()],
    runtimes: [Evidence; RUNTIMES.len()],
}

impl Detection {
    pub fn tool(&self, tool: Tool) -> Evidence {
        self.tools[tool as usize]
    }

    pub fn runtime(&self, runtime: Runtime) -> Evidence {
        self.runtimes[runtime as usize]
    }
}

/// 仅在用户要求时从后台线程调用。Windows、macOS 和 Linux 仅作文件检测。
/// 其他平台与无法确认的文件均保留“未确认”。
pub fn detect_local() -> Detection {
    #[cfg(windows)]
    {
        windows::detect()
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        unix::detect()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Detection::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_no_unearned_results() {
        let empty = Detection::default();
        for tool in TOOLS {
            assert_eq!(empty.tool(tool), Evidence::Unconfirmed);
        }
        for runtime in RUNTIMES {
            assert_eq!(empty.runtime(runtime), Evidence::Unconfirmed);
        }
    }
}
