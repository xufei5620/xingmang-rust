//! Pinned npm platform packages and Google's Mac release. Tree hashes cover
//! the exact files retained by the native extractor, including companions.
use super::{Result, Spec, Tool};
const UNAVAILABLE: &str = "当前平台的独立安装包还在核对，仍可试用配置。";

pub(super) fn resolve(tool: Tool, platform: &str, arch: &str) -> Result<Spec> {
    let (os, cpu, target) = match (platform, arch, tool) {
        ("macos", "x86_64", _) => ("darwin", "x64", "x86_64-apple-darwin"),
        ("macos", "aarch64", _) => ("darwin", "arm64", "aarch64-apple-darwin"),
        ("linux", "x86_64", Tool::Codex) => ("linux", "x64", "x86_64-unknown-linux-musl"),
        ("linux", "aarch64", Tool::Codex) => ("linux", "arm64", "aarch64-unknown-linux-musl"),
        ("linux", "x86_64", _) => ("linux", "x64", "x86_64-unknown-linux-gnu"),
        ("linux", "aarch64", _) => ("linux", "arm64", "aarch64-unknown-linux-gnu"),
        _ => return Err(UNAVAILABLE),
    };
    let (package, version, package_version, url, integrity, bytes, expanded, tree) = match (
        os, cpu, tool,
    ) {
        ("darwin", "x64", Tool::Claude) => (
            "@anthropic-ai/claude-code-darwin-x64",
            "2.1.347",
            "2.1.347",
            "https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-x64/-/claude-code-darwin-x64-2.1.347.tgz",
            "sha512-/DnqETn7XRank98J6cdBhJxbkkioY0FLhwmqTMJNN0eRw8N8j9qBLzbtIvV9ePqRgbkKXsP6T0JetosC3xD3sA==",
            152616565,
            305037209,
            "r1Fh/vKrD7QY0ePTBmHa6kpKqltxvmeraVTZQBR8C7Q=",
        ),
        ("darwin", "arm64", Tool::Claude) => (
            "@anthropic-ai/claude-code-darwin-arm64",
            "2.1.347",
            "2.1.347",
            "https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/-/claude-code-darwin-arm64-2.1.347.tgz",
            "sha512-32whkcx3Zi5qJvZfdx3HneraI36Ch3ET7YgpXIAHRYHkhSIAbWfZ2YANTw7zAOFiNcAfD6eMORQHuZy0DfJMAQ==",
            153496396,
            325017665,
            "l4+cW7O7c+p2Cl85h/U9bmomW+PoIFDlBX5nE4LJZoI=",
        ),
        ("darwin", "x64", Tool::Codex) => (
            "@openai/codex",
            "0.177.4",
            "0.177.4-darwin-x64",
            "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-darwin-x64.tgz",
            "sha512-bOV0V5q7fUYrZngA2WTbhifGigA1OR4ihub5oBkiokG8uBtoeBoZm7cg4icYQPhqpcB/tuR2doKMa9xZKSFpuQ==",
            152270085,
            395263590,
            "H/iIKR3ngYyb2ZGmiBmeraVHIZ8hBIXNwD/WolENb6s=",
        ),
        ("darwin", "arm64", Tool::Codex) => (
            "@openai/codex",
            "0.177.4",
            "0.177.4-darwin-arm64",
            "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-darwin-arm64.tgz",
            "sha512-3oTLmYi96o82dAFaxdxj0k1csY1Jw4if54aIrYUB1rE5UWNPv/mLzCQW9R4HjsVkuAOn4PUltYc41IJMDBh/9Q==",
            141431477,
            373131134,
            "BEZY7KztndkeZa/KAdft/6Q6Tu/4w9E+P7Nio0IqHyc=",
        ),
        ("darwin", "x64", Tool::Grok) => (
            "@xai-official/grok-darwin-x64",
            "1.0.112",
            "1.0.112",
            "https://registry.npmjs.org/@xai-official/grok-darwin-x64/-/grok-darwin-x64-1.0.112.tgz",
            "sha512-SePaMRZDW05Kq109Nzl7gBT22cyVFMQSLjvOrT0aKqJEVQvrESEJxiaLiONc0Bjj/5cEFg4qDDZgCmxq4E6/Cg==",
            59699269,
            265176920,
            "x004HX1D2ZFpalOjpi8+qn4USc1x2VU25vDK1w2yxX8=",
        ),
        ("darwin", "arm64", Tool::Grok) => (
            "@xai-official/grok-darwin-arm64",
            "1.0.112",
            "1.0.112",
            "https://registry.npmjs.org/@xai-official/grok-darwin-arm64/-/grok-darwin-arm64-1.0.112.tgz",
            "sha512-puiw+zmtQmxPM22Rs/plpa+XsjnXaI3jOx78nn0YIl4TtrREpr83IyvsuKJ3YC6wnB3QkqTT42Z6X+W3LMTZTQ==",
            53181094,
            246795872,
            "h0cZxbMTkX1h9FtLR07SJjwPh9WvNsKviTSJrlFisNE=",
        ),
        ("linux", "x64", Tool::Claude) => (
            "@anthropic-ai/claude-code-linux-x64",
            "2.1.347",
            "2.1.347",
            "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/-/claude-code-linux-x64-2.1.347.tgz",
            "sha512-13ZShVMwoWtibYvT+gl3wEDTiwkFo1sVYtXRWNKirgxkgtxa298K0ycR2L200qy3SGQpaYur4+D7V2FqAKfmSQ==",
            158973891,
            313025866,
            "zQdAyvYFuSbgjD2lS63FmfMRzVFwS4YrI29/jgdREFY=",
        ),
        ("linux", "arm64", Tool::Claude) => (
            "@anthropic-ai/claude-code-linux-arm64",
            "2.1.347",
            "2.1.347",
            "https://registry.npmjs.org/@anthropic-ai/claude-code-linux-arm64/-/claude-code-linux-arm64-2.1.347.tgz",
            "sha512-w43y3GcHNgd0OBGfg5jZHyIqlvEqriCvQ7ky4wiI7H6NAra3kyedCJiqA2iHD5h4NSkMhxoqkFnuzlOZbzglOw==",
            163155359,
            335341802,
            "+HTj+T6SnerbOfmHiB/cCnFNNXHE3GL652M6R44MK0o=",
        ),
        ("linux", "x64", Tool::Codex) => (
            "@openai/codex",
            "0.177.4",
            "0.177.4-linux-x64",
            "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-linux-x64.tgz",
            "sha512-DRvCCqRt4krDATyxcEYVHHniCshGkSlDOAyZXp0APe1y9F3ZFlDnNKZSnGVtQVUPhjR/h5t4GeT8jCp/kUnfFw==",
            156572468,
            419475578,
            "uuaIbmjyNkP86+JIfeCzQIIjhA+kBQ/QpIZ/NbAVgBI=",
        ),
        ("linux", "arm64", Tool::Codex) => (
            "@openai/codex",
            "0.177.4",
            "0.177.4-linux-arm64",
            "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-linux-arm64.tgz",
            "sha512-vjnkpPe0ZsQRgJSin3gjQ7pxkwXwjNKl6JCVna1aATurelz76ezktRGvjhkZY+T8GK/bGsjFiBgVAtOXt1nM1Q==",
            158903045,
            420644740,
            "oh6qvxU1WUENhY3IH1e9b6v+zkE1EIycgizyeHg0x9I=",
        ),
        ("linux", "x64", Tool::Grok) => (
            "@xai-official/grok-linux-x64",
            "1.0.112",
            "1.0.112",
            "https://registry.npmjs.org/@xai-official/grok-linux-x64/-/grok-linux-x64-1.0.112.tgz",
            "sha512-9FQNq6CW/OLjnAho9XJ9ttJpCgkuGuI+1s4vL8topM1tZ9Q3HVnqrEqtGuB4GTeYJfqDoTwD8ZrLsYbUNQl9OQ==",
            59980991,
            273058106,
            "bwMMISKbCFGT56CG/ms7dX25iQDABEtWMmxBA+xJ/ek=",
        ),
        ("linux", "arm64", Tool::Grok) => (
            "@xai-official/grok-linux-arm64",
            "1.0.112",
            "1.0.112",
            "https://registry.npmjs.org/@xai-official/grok-linux-arm64/-/grok-linux-arm64-1.0.112.tgz",
            "sha512-lj3UxzzAGOtnpsr0s8ntjgmRzlJjyd5uTSUxQryQVc4YQorvGeAljDjZh68C5BcN6CY3GNDX6WdV5BLdh4ObaA==",
            54662802,
            236677997,
            "pJ3amdoJEne5cwfQwpa0BMYP5Jfzk3qzrYonbGffCZw=",
        ),
        ("darwin", "x64", Tool::AntigravityCli) => (
            "Antigravity CLI",
            "1.6.1",
            "1.6.1",
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.1-5833254750781440/darwin-x64/cli_mac_x64.tar.gz",
            "sha512-nBZ56ci+4XWhv+oBGzHfFiHjB4qfYOXUuDoGX2SvgPCGF7nUDZjVBXSo0JNFtsHLLM9ipfKSygCThsqNfLchXg==",
            114707942,
            315486432,
            "IR1IuDwswiFlr+10xEL6Tjf5I0H3inzvGtYR+7v4MzM=",
        ),
        ("darwin", "arm64", Tool::AntigravityCli) => (
            "Antigravity CLI",
            "1.6.1",
            "1.6.1",
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.1-5833254750781440/darwin-arm/cli_mac_arm64.tar.gz",
            "sha512-1SDzuCmGIT82sFIgzm/Uskm01BpaxrGN49uBYx15u7bPmWVQ6+dOfEbGOOEengGjrwWp2Vw3XfS+lWqsTJYeeA==",
            106988835,
            300404064,
            "+yvB9tkqSQWZ+lGfsObQe/C/rMHN6HyRtwhHTw22a4o=",
        ),
        _ => return Err(UNAVAILABLE),
    };
    Ok(Spec {
        tool,
        package: package.into(),
        version: version.into(),
        package_version: package_version.into(),
        os,
        cpu,
        target,
        url,
        integrity,
        bytes,
        expanded,
        tree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use xingmang_install_core::ExactVersion;

    #[test]
    fn only_verified_combinations_have_a_build() {
        for os in ["macos", "linux"] {
            for arch in ["x86_64", "aarch64"] {
                for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
                    let value = Spec::for_platform(tool, os, arch);
                    if tool == Tool::AntigravityCli && os == "linux" {
                        assert!(value.is_err());
                        continue;
                    }
                    let spec = value.unwrap();
                    assert_eq!(spec.standalone(), tool == Tool::AntigravityCli);
                    assert!(ExactVersion::parse(&spec.version).is_some());
                    assert!(spec.target.starts_with(arch));
                    assert!(spec.entry().ends_with(spec.id()));
                    assert!(!spec.entry().ends_with(".exe"));
                    assert!(
                        spec.bytes > 0 && spec.bytes <= spec.limit() && spec.expanded >= spec.bytes
                    );
                    assert_eq!(
                        STANDARD
                            .decode(spec.integrity.strip_prefix("sha512-").unwrap())
                            .unwrap()
                            .len(),
                        64
                    );
                    assert_eq!(STANDARD.decode(spec.tree).unwrap().len(), 32);
                    assert!(Spec::target_spec(tool, os, arch, Channel::Alternate).is_err());
                    if spec.standalone() {
                        assert!(spec.url.starts_with(
                            "https://storage.googleapis.com/antigravity-public/antigravity-cli/"
                        ));
                    } else {
                        assert!(spec.parent_integrity().is_some());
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
                }
            }
            assert!(resolve(Tool::Grok, os, "x86").is_err());
            assert!(resolve(Tool::CodexDesktop, os, "x86_64").is_err());
        }
    }
}
