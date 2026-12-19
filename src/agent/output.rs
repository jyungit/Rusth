//! Keep the last command pageable without tying memory use to its output size.
use super::{Output, TAIL};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

#[derive(Default)]
pub(super) struct Archive {
    file: Option<File>,
    stored: u64,
    pending: Vec<u8>,
    failed: bool,
}

impl Archive {
    pub fn push(&mut self, bytes: &[u8]) {
        if self.failed {
            return;
        }
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= TAIL && self.flush().is_err() {
            self.failed = true;
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.file.is_none() {
            self.file = Some(tempfile::tempfile()?);
        }
        let file = self.file.as_mut().unwrap();
        file.seek(SeekFrom::Start(self.stored))?;
        file.write_all(&self.pending)?;
        self.stored += self.pending.len() as u64;
        self.pending.clear();
        Ok(())
    }

    fn read(&mut self, offset: u64) -> io::Result<(String, u64)> {
        if self.failed {
            return Err(io::Error::other(
                "临时输出存储失败，仅可读取状态中的末尾输出",
            ));
        }
        let total = self.stored + self.pending.len() as u64;
        if offset > total {
            return Err(io::Error::other("偏移量超出命令输出范围"));
        }
        let count = (total - offset).min(TAIL as u64) as usize;
        let mut data = vec![0; count];
        let disk = self.stored.saturating_sub(offset).min(count as u64) as usize;
        if disk > 0 {
            let file = self.file.as_mut().unwrap();
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut data[..disk])?;
        }
        if count > disk {
            let start = offset.saturating_sub(self.stored) as usize;
            data[disk..].copy_from_slice(&self.pending[start..start + count - disk]);
        }
        if let Err(e) = std::str::from_utf8(&data) {
            if e.error_len().is_some() {
                return Err(io::Error::other("请使用返回的 UTF-8 字节偏移量"));
            }
            data.truncate(e.valid_up_to());
        }
        Ok((String::from_utf8(data).expect("validated UTF-8"), total))
    }
}

impl Output {
    pub(super) fn page(&mut self, offset: u64, expected: Option<String>) -> Value {
        let Some(id) = self.command_id.map(|id| id.to_string()) else {
            return json!({"error":"尚未执行命令"});
        };
        if expected.is_some_and(|value| value != id) {
            return json!({"error":"命令已变化","code":"command_changed"});
        }
        match self.archive.read(offset) {
            Ok((text, total)) => {
                let end = offset + text.len() as u64;
                json!({"command_id":id,"output":text,"bytes":text.len(),"total":total,
                    "next_offset":(end<total).then_some(end),"running":self.running,"exit_code":self.exit})
            }
            Err(err) => json!({"error":err.to_string()}),
        }
    }
}

// Send exactly one line to interactive Bash. The child receives literal script
// text, including quotes and newlines, and cannot overwrite the PTY prompt.
pub(super) fn bash_script(script: &str) -> String {
    let body = script
        .replace("\r\n", "\n")
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("bash --noprofile --norc -c $'{body}'")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_round_trip_across_utf8_and_disk_boundaries() {
        let data = "中文📁\n".repeat(19011);
        let mut a = Archive::default();
        for c in data.chars() {
            a.push(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
        let mut joined = String::new();
        while joined.len() < data.len() {
            let (page, total) = a.read(joined.len() as u64).unwrap();
            assert_eq!(total, data.len() as u64);
            assert!(!page.is_empty());
            joined += &page;
        }
        assert_eq!(data, joined);
        assert!(a.read(1).is_err());
        assert!(a.read(u64::MAX).is_err());
    }

    #[test]
    fn script_uses_a_single_pty_line() {
        let command = bash_script("a='hello'\r\nprintf '%s\\n' \"$a\"\n");
        assert!(!command.chars().any(char::is_control));
        assert!(command.contains(r"a=\'hello\'\nprintf \'%s\\n\'"));
    }
}
