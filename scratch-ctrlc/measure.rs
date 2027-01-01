
/// Scratch, never merged: `ctrl_c_cancels_a_batch_and_writes_nothing`'s
/// batch, many times side by side, each trial a line.
#[cfg(unix)]
#[test]
fn scratch_measure() {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    let Ok(n) = std::env::var("SCRATCH_N") else {
        return;
    };
    let n: usize = n.parse().unwrap();
    let at_once: usize = std::env::var("SCRATCH_AT_ONCE").unwrap().parse().unwrap();
    let delays: Vec<u64> = std::env::var("SCRATCH_DELAYS")
        .unwrap()
        .split(',')
        .map(|d| d.parse().unwrap())
        .collect();
    let out = std::env::var("SCRATCH_OUT").unwrap();
    let tag = std::env::var("SCRATCH_TAG").unwrap();
    let ms = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
    let ops: String = (0..3000)
        .map(|i| {
            format!("{{\"method\":\"net.add\",\"params\":{{\"block\":\"breakout\",\"name\":\"N{i}\",\"id\":\"n{i}\"}}}}\n")
        })
        .collect();
    let next = AtomicUsize::new(0);
    let logs = |run: &Path| -> String {
        fs::read_dir(run)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
            .map(|e| fs::read_to_string(e.path()).unwrap_or_default())
            .collect()
    };
    std::thread::scope(|s| {
        for _ in 0..at_once {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= n {
                        return;
                    }
                    let delay = delays[i % delays.len()];
                    let p = Pair::breakout();
                    let board = p.daemon.join("board");
                    let before = ryueda_files(&board);
                    let mut child = ryueda_std(&p.run)
                        .current_dir(&board)
                        .args(["batch", "-"])
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .unwrap();
                    let mut stdin = child.stdin.take().unwrap();
                    stdin.write_all(ops.as_bytes()).unwrap();
                    drop(stdin);
                    std::thread::sleep(Duration::from_millis(delay));
                    // SAFETY: a signal to a child this test spawned.
                    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
                    let (sent, t) = (ms(), Instant::now());
                    let o = child.wait_with_output().unwrap();
                    let took = t.elapsed().as_millis();
                    let at_exit = ryueda_files(&board) != before;
                    // Until the daemon is done with the batch, if it has it.
                    let wait = Instant::now();
                    let mut log = logs(&p.run);
                    while wait.elapsed() < Duration::from_secs(90) {
                        let (r, f) = (log.contains("SCRATCH registered"), log.contains("SCRATCH finished"));
                        if f || (!r && wait.elapsed() > Duration::from_secs(8)) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                        log = logs(&p.run);
                    }
                    std::thread::sleep(Duration::from_millis(300));
                    let at_end = ryueda_files(&board) != before;
                    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
                    let line = json!({
                        "tag": tag, "delay": delay, "exit": o.status.code(), "took": took,
                        "code": v["error"]["code"], "answered": v["error"]["details"]["answered"],
                        "message": v["error"]["message"], "sent": sent as u64,
                        "changed_at_exit": at_exit, "changed_at_end": at_end,
                        "log": log.lines().filter(|l| l.starts_with("SCRATCH")).collect::<Vec<_>>(),
                        "stderr": String::from_utf8_lossy(&o.stderr).chars().take(300).collect::<String>(),
                    });
                    let mut f = fs::OpenOptions::new().create(true).append(true).open(&out).unwrap();
                    f.write_all(format!("{line}\n").as_bytes()).unwrap();
                }
            });
        }
    });
}
