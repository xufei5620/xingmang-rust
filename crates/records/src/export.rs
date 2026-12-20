use crate::{MAX_INPUT_BYTES, ParseError, Record, demo::SOURCES, parser::parse_for_export};
use std::fmt::{self, Write};

pub const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;

pub struct Export {
    pub text: String,
    pub count: usize,
    pub incomplete: bool,
}

impl fmt::Debug for Export {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Export")
            .field("count", &self.count)
            .field("incomplete", &self.incomplete)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportError {
    SourceChanged,
    UnknownDemo,
    Read(ParseError),
    OutputTooLarge,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceChanged => f.write_str("备份内容与预览时不同，请重新选择备份后再导出。"),
            Self::UnknownDemo => f.write_str("无法确认这是内置示例，请重新选择对话备份。"),
            Self::Read(error) => write!(f, "无法导出这份对话。{error}请重新选择备份。"),
            Self::OutputTooLarge => f.write_str("导出内容超过 16 MiB，无法生成 Markdown 文件。"),
        }
    }
}

impl std::error::Error for ExportError {}

/// Export only the file selected for this preview. Check the exact bytes
/// before parsing and never use mutable presentation fields as export input.
pub fn export_markdown(bytes: &[u8], preview: &Record) -> Result<Export, ExportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ExportError::Read(ParseError::TooLarge));
    }
    if !preview.matches_source(bytes) {
        return Err(ExportError::SourceChanged);
    }
    let record = parse_for_export(bytes).map_err(ExportError::Read)?;
    let count = record.messages.len();
    let mut output = Markdown(String::with_capacity(1024));
    output
        .render(&record)
        .map_err(|_| ExportError::OutputTooLarge)?;
    Ok(Export {
        text: output.0,
        count,
        incomplete: record.truncated,
    })
}

pub fn demo_markdown(preview: &Record) -> Result<Export, ExportError> {
    let source = SOURCES
        .iter()
        .find(|source| preview.matches_source(source.as_bytes()))
        .ok_or(ExportError::UnknownDemo)?;
    export_markdown(source.as_bytes(), preview)
}

// Bound every write, including indentation and separators. Refuse oversized
// output instead of returning something the caller could save as complete.
struct Markdown(String);

impl Write for Markdown {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if value.len() > MAX_EXPORT_BYTES - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(value);
        Ok(())
    }
}

impl Markdown {
    fn render(&mut self, record: &Record) -> fmt::Result {
        writeln!(self, "# {} 对话记录\n", record.tool.label())?;
        if record.truncated {
            self.write_str("> **记录不完整**　备份中有无法读取的内容，仅导出可读消息。\n\n")?;
        }
        writeln!(self, "共 {} 条消息。\n", record.messages.len())?;
        for message in &record.messages {
            writeln!(self, "## {}\n", message.role.label())?;
            self.literal(&message.text)?;
        }
        Ok(())
    }

    // Each untrusted line is a CommonMark indented code block. It cannot
    // terminate a fence or supply an active image, HTML tag or link target.
    // Handle standalone CR too, before any editor normalizes line endings.
    fn literal(&mut self, text: &str) -> fmt::Result {
        self.write_str("    ")?;
        let mut after_cr = false;
        for c in text.chars() {
            match c {
                '\n' if after_cr => {}
                '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => self.write_str("\n    ")?,
                '\t' => self.write_char(c)?,
                c if c.is_control() => self.write_char('\u{fffd}')?,
                _ => self.write_char(c)?,
            }
            after_cr = c == '\r';
        }
        self.write_str("\n\n")
    }
}
