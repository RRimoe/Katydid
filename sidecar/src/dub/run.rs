use crate::worker::hide_window;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const KEEP_ERRORS: usize = 40;

pub struct Finished {
    pub ok: bool,
    pub output: Vec<String>,
    pub errors: String,
}

pub fn run(mut cmd: Command, stop: &dyn Fn() -> bool, mut on_line: impl FnMut(&str)) -> Result<Finished, String> {
    hide_window(&mut cmd);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let (tx, rx) = mpsc::channel::<(bool, String)>();
    let mut readers = Vec::new();
    let pipes: [(bool, Option<Box<dyn Read + Send>>); 2] = [
        (true, child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
        (false, child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
    ];
    for (is_output, pipe) in pipes {
        let Some(pipe) = pipe else { continue };
        let tx = tx.clone();
        readers.push(thread::spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut raw = Vec::new();
            while reader.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&raw).trim_end().to_string();
                raw.clear();
                if tx.send((is_output, text)).is_err() {
                    break;
                }
            }
        }));
    }
    drop(tx);
    let mut output = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok((true, line)) => {
                on_line(&line);
                output.push(line);
            }
            Ok((false, line)) => {
                if errors.len() == KEEP_ERRORS {
                    errors.remove(0);
                }
                errors.push(line);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if stop() {
            kill_all(&mut child);
            let _ = child.wait();
            return Err("stopped".into());
        }
    }
    for r in readers {
        let _ = r.join();
    }
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("{name}: {e}"))? {
            break status;
        }
        if stop() {
            kill_all(&mut child);
        }
        thread::sleep(Duration::from_millis(50));
    };
    Ok(Finished { ok: status.success(), output, errors: errors.join("\n") })
}

fn kill_all(child: &mut Child) {
    let id = child.id();
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("taskkill");
        c.args(["/F", "/T", "/PID", &id.to_string()]);
        c
    } else {
        let mut c = Command::new("kill");
        c.args(["-KILL", "--", &format!("-{id}")]);
        c
    };
    hide_window(&mut cmd);
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn collects_output_and_errors() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("echo one; echo bad >&2; echo two; exit 3");
        let mut seen = 0;
        let r = run(cmd, &|| false, |_| seen += 1).unwrap();
        assert!(!r.ok);
        assert_eq!((r.output.join(","), r.errors.as_str(), seen), ("one,two".into(), "bad", 2));
    }

    #[test]
    fn stops_a_running_program() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let started = Instant::now();
        assert!(run(cmd, &|| true, |_| {}).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stops_what_the_program_started_too() {
        let mark = format!("{}.5", 3000 + std::process::id() % 1000);
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!("sleep {mark} & wait"));
        let started = Instant::now();
        assert!(run(cmd, &|| started.elapsed() > Duration::from_millis(400), |_| {}).is_err());
        thread::sleep(Duration::from_millis(200));
        let left = Command::new("pgrep").args(["-f", &format!("^sleep {mark}")]).output().unwrap();
        assert!(left.stdout.is_empty());
    }
}
