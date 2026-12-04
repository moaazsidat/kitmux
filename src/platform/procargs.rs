//! Reading macOS's `KERN_PROCARGS2` buffers: a process's argv and environment.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

pub struct ProcArgs {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Parses a macOS `KERN_PROCARGS2` buffer into `(argv, env)`.
pub fn parse_procargs2(buf: &[u8]) -> Option<ProcArgs> {
    if buf.len() < 4 {
        return None;
    }
    let argc = i32::from_ne_bytes(buf[..4].try_into().ok()?);
    if argc <= 0 {
        return None;
    }
    let argc = argc as usize;
    let mut i = 4;
    // Skip exec_path up to its terminating NUL.
    while i < buf.len() && buf[i] != 0 {
        i += 1;
    }
    // Skip trailing NUL alignment padding after exec_path.
    while i < buf.len() && buf[i] == 0 {
        i += 1;
    }

    let mut argv = Vec::with_capacity(argc.min(64));
    for _ in 0..argc {
        if i >= buf.len() {
            break;
        }
        let start = i;
        while i < buf.len() && buf[i] != 0 {
            i += 1;
        }
        argv.push(String::from_utf8_lossy(&buf[start..i]).into_owned());
        if i < buf.len() {
            i += 1; // skip NUL
        }
    }

    let mut env = Vec::new();
    while i < buf.len() {
        if buf[i] == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < buf.len() && buf[i] != 0 {
            i += 1;
        }
        let entry = String::from_utf8_lossy(&buf[start..i]);
        if let Some((k, v)) = entry.split_once('=') {
            env.push((k.to_string(), v.to_string()));
        }
        if i < buf.len() {
            i += 1;
        }
    }

    (!argv.is_empty()).then_some(ProcArgs { argv, env })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_procargs2_buffer() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&2i32.to_ne_bytes());
        buf.extend_from_slice(b"/usr/local/bin/claude\0\0\0");
        buf.extend_from_slice(b"claude\0--model\0");
        buf.extend_from_slice(b"HOME=/Users/me\0CLAUDE_CONFIG_DIR=/Users/me/.claude-work\0");

        let parsed = parse_procargs2(&buf).unwrap();
        assert_eq!(parsed.argv, ["claude", "--model"]);
        assert_eq!(
            parsed.env,
            [
                ("HOME".to_string(), "/Users/me".to_string()),
                ("CLAUDE_CONFIG_DIR".to_string(), "/Users/me/.claude-work".to_string()),
            ]
        );
    }
}
