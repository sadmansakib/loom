use super::*;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn small_stream_passes_through_whole() {
    let (mut writer, reader) = tokio::io::duplex(64);
    writer.write_all(b"hello").await.unwrap();
    drop(writer);
    assert_eq!(
        read_capped(reader, STREAM_HEAD_BYTES, STREAM_TAIL_BYTES)
            .await
            .unwrap(),
        b"hello"
    );
}

#[tokio::test]
async fn oversized_stream_keeps_head_tail_and_marker() {
    let (mut writer, reader) = tokio::io::duplex(64);
    #[allow(clippy::cast_sign_loss)] // `i % 251` is non-negative
    let payload: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    // Produce concurrently: the duplex buffer is tiny, so a sequential
    // write-then-read would deadlock on a full pipe.
    let producer = tokio::spawn(async move {
        writer.write_all(&payload).await.unwrap();
    });
    let kept = read_capped(reader, STREAM_HEAD_BYTES, STREAM_TAIL_BYTES)
        .await
        .unwrap();
    producer.await.unwrap();
    #[allow(clippy::cast_sign_loss)] // `i % 251` is non-negative
    let payload: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    let marker = b"... [";
    let cut = kept
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("omission marker present");
    let (head_part, rest) = kept.split_at(cut);
    assert_eq!(head_part, &payload[..head_part.len()]);
    assert!(head_part.len() <= STREAM_HEAD_BYTES);
    // The marker names exactly the dropped middle…
    let marker_end = rest
        .iter()
        .position(|&b| b == b'\n')
        .expect("marker ends with newline");
    let marker_text = String::from_utf8_lossy(&rest[..marker_end]).into_owned();
    let omitted = 300_000 - head_part.len() - STREAM_TAIL_BYTES;
    assert_eq!(marker_text, format!("... [{omitted} bytes omitted] ..."));
    // …and the tail matches the end of the payload.
    let tail_part = &rest[marker_end + 1..];
    assert_eq!(tail_part, &payload[300_000 - STREAM_TAIL_BYTES..]);
}

#[tokio::test]
async fn stream_under_the_windows_keeps_nothing_dropped() {
    // Just under the head window: nothing to omit, everything kept.
    let (mut writer, reader) = tokio::io::duplex(64);
    let payload = vec![b'x'; STREAM_HEAD_BYTES - 1];
    let producer = tokio::spawn(async move {
        writer.write_all(&payload).await.unwrap();
    });
    let kept = read_capped(reader, STREAM_HEAD_BYTES, STREAM_TAIL_BYTES)
        .await
        .unwrap();
    producer.await.unwrap();
    let payload = vec![b'x'; STREAM_HEAD_BYTES - 1];
    assert_eq!(kept, payload);
}

#[tokio::test]
async fn dropping_the_future_kills_the_whole_process_group() {
    use loom_kernel::tool::ToolContext;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    // A unique marker so pgrep cannot collide with anything else on the
    // machine. The `&` subshell stays a `sh` whose argv embeds the
    // marker (an `exec` would drop it), and the parent `exec`s a sleep
    // so both hold the stdout pipe open — the read side only ends when
    // the whole group is killed.
    const MARKER: &str = "loom-grp-9873";
    // Leftovers from an earlier failed run of this very test would
    // satisfy the liveness probe and mask the behaviour under test.
    let _ = std::process::Command::new("pkill")
        .arg("-f")
        .arg(MARKER)
        .output();
    let root = std::env::temp_dir().join("loom-exec-grp-test");
    std::fs::create_dir_all(&root).unwrap();
    let ctx = ToolContext::new(root, CancellationToken::new(), Duration::from_secs(120));
    let script = format!("while :; do sleep 0.5; done & exec sleep 3000 # {MARKER}");
    let args = vec!["-c".to_owned(), script];

    // Cancelling the task drops the future mid-run — the same
    // cancellation path a timeout or Ctrl-C takes in production.
    let sandbox = crate::sandbox::Sandbox::resolve(
        &ctx.workspace_root,
        crate::sandbox::SandboxGrants::from_rule(None),
    );
    let task = tokio::spawn(async move {
        run_bounded("sh", &args, &ctx, &ExecLimits::default(), &sandbox).await
    });
    let alive = || {
        std::process::Command::new("pgrep")
            .arg("-f")
            .arg(MARKER)
            .output()
            .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
    };
    // Hold the future briefly so the group is up, then drop it: the
    // group must die, orphans included.
    let mut up = false;
    for _ in 0..50 {
        if alive() {
            up = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(up, "test setup: the process group never came up");

    task.abort();

    let mut dead = false;
    for _ in 0..50 {
        if !alive() {
            dead = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(dead, "dropping the future must kill grandchildren too");
}

#[tokio::test]
async fn a_leaked_descendant_holding_the_pipes_is_reaped() {
    use loom_kernel::tool::ToolContext;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    // The command exits at once but its background child inherits the
    // output pipes and lives on — the exact shape of a leaking test.
    // Collection must still finish: grace, group reap, EOF. The odd
    // duration doubles as the cleanup marker: it rides the holder's
    // argv (a `# comment` would swallow the `&`).
    let _ = std::process::Command::new("pkill")
        .arg("-f")
        .arg("sleep 29991")
        .output();
    let root = std::env::temp_dir().join("loom-exec-hold-test");
    std::fs::create_dir_all(&root).unwrap();
    let ctx = ToolContext::new(root, CancellationToken::new(), Duration::from_secs(120));
    let sandbox = crate::sandbox::Sandbox::resolve(
        &ctx.workspace_root,
        crate::sandbox::SandboxGrants::from_rule(None),
    );
    let args = vec![
        "-c".to_owned(),
        String::from("sleep 29991 &\nexec /usr/bin/true"),
    ];

    let started = tokio::time::Instant::now();
    let outcome = run_bounded("sh", &args, &ctx, &ExecLimits::default(), &sandbox)
        .await
        .expect("bounded run despite pipe-holding descendant");
    // Grace (2s) + reap + drain — anything near the forced window means
    // the reap path regressed; a hang would never return at all.
    assert!(
        started.elapsed() < STREAM_EOF_GRACE + STREAM_FORCED_GRACE,
        "collection should finish shortly after the grace window"
    );
    assert!(outcome.output.status.success());
    // The reap closed the pipes, so EOF arrived naturally: the stream is
    // whole (empty), not marked truncated.
    assert_eq!(outcome.output.stdout.len(), 0);
    assert_eq!(outcome.output.stderr.len(), 0);
    assert!(
        !outcome.pipe_hold_truncated,
        "a reaped group is not an escaped holder"
    );
    // Belt and braces: nothing from this test outlives it.
    let _ = std::process::Command::new("pkill")
        .arg("-f")
        .arg("sleep 29991")
        .output();
}

#[tokio::test]
async fn an_escaped_descendant_marks_the_stream_truncated() {
    use loom_kernel::tool::ToolContext;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    // A descendant that starts its own session survives the group reap
    // and keeps holding the pipes; collection must give up with the
    // truncation marker rather than hang. Perl's setsid is the portable
    // way to escape the process group on both macOS and Linux.
    const MARKER: &str = "loom-esc-7731";
    let _ = std::process::Command::new("pkill")
        .arg("-f")
        .arg(MARKER)
        .output();
    let root = std::env::temp_dir().join("loom-exec-esc-test");
    std::fs::create_dir_all(&root).unwrap();
    let ctx = ToolContext::new(root, CancellationToken::new(), Duration::from_secs(120));
    let sandbox = crate::sandbox::Sandbox::resolve(
        &ctx.workspace_root,
        // Unsandboxed on purpose: under bwrap the descendant dies with its
        // PID namespace, so nothing can escape and there is no hold to mark.
        crate::sandbox::SandboxGrants {
            enabled: false,
            ..crate::sandbox::SandboxGrants::from_rule(None)
        },
    );
    let args = vec![
        "-c".to_owned(),
        format!(
            "perl -e 'use POSIX qw(setsid); setsid; $0 = \"{MARKER}\"; sleep 3000' & \
                 exec /usr/bin/true"
        ),
    ];

    let started = tokio::time::Instant::now();
    let outcome = run_bounded("sh", &args, &ctx, &ExecLimits::default(), &sandbox)
        .await
        .expect("bounded run despite escaped descendant");
    assert!(
        started.elapsed() < STREAM_EOF_GRACE + STREAM_FORCED_GRACE + Duration::from_secs(3),
        "both grace windows must bound collection"
    );
    assert!(outcome.output.status.success());
    assert!(
        outcome.pipe_hold_truncated,
        "an escaped holder must flag the truncation cause"
    );
    let stdout = String::from_utf8_lossy(&outcome.output.stdout);
    assert!(
        stdout.contains(HELD_PIPE_MARKER),
        "stream must be marked truncated, got: {stdout:?}"
    );
    // Do not leak the escaped sleeper into later tests.
    let _ = std::process::Command::new("pkill")
        .arg("-f")
        .arg(MARKER)
        .output();
}
