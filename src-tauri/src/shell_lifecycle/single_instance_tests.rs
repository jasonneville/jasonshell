//! Unit tests for `single_instance` (split out to keep the module readable).

use super::*;
use std::sync::atomic::AtomicUsize;

fn unique(tag: &str) -> String {
    format!(
        "JasonShell-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn test_pipe_name(tag: &str) -> String {
    format!("\\\\.\\pipe\\{}", unique(tag))
}

fn sid() -> String {
    win::current_user_sid_string().expect("sid")
}

fn start(
    name: &str,
    io_timeout: Duration,
    handler: impl Fn(Vec<String>) -> Reply + Send + Sync + 'static,
) -> PipeServer {
    let pipe = create_pipe_instance(name, &sid()).expect("pipe");
    PipeServer::start(pipe, Arc::new(handler), ServerConfig { io_timeout }).expect("server")
}

fn fast_client() -> ClientConfig {
    ClientConfig {
        connect_timeout: Duration::from_millis(1500),
        io_timeout: Duration::from_millis(1500),
    }
}

fn argv(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn names_are_per_session_and_per_user() {
    let a = names_for(1, "S-1-5-21-1-2-3-1001");
    let b = names_for(1, "S-1-5-21-1-2-3-1002");
    let c = names_for(2, "S-1-5-21-1-2-3-1001");
    assert_ne!(a.mutex, b.mutex);
    assert_ne!(a.pipe, b.pipe);
    assert_ne!(a.pipe, c.pipe, "session id is part of the pipe name");
    assert!(a.mutex.starts_with("Local\\JasonShell.Instance."));
    assert!(a.pipe.starts_with("\\\\.\\pipe\\JasonShell-1-"));
    assert!(
        !a.pipe.contains("S-1-5"),
        "raw SID must not appear in names"
    );
}

#[test]
fn dacl_grants_only_the_named_sid() {
    assert_eq!(pipe_sddl("S-1-5-21-9"), "D:P(A;;GA;;;S-1-5-21-9)");
}

#[test]
fn frame_bounds_and_request_validation() {
    assert!(!frame_length_is_valid(0));
    assert!(frame_length_is_valid(1));
    assert!(frame_length_is_valid(MAX_FRAME as u32));
    assert!(!frame_length_is_valid(MAX_FRAME as u32 + 1));
    assert!(!frame_length_is_valid(u32::MAX));

    let huge = Request {
        v: 1,
        argv: vec!["x".repeat(MAX_FRAME)],
    };
    assert!(encode_frame(&huge).is_err());

    assert!(parse_request(br#"{"v":1,"argv":["search"]}"#).is_ok());
    assert!(parse_request(br#"{"v":2,"argv":[]}"#).is_err());
    assert!(parse_request(br#"{"v":1,"argv":[],"cmd":"calc"}"#).is_err());
    assert!(parse_request(b"not json").is_err());
    assert!(parse_request(b"\xff\xfe").is_err());
    let many = format!(
        r#"{{"v":1,"argv":[{}]}}"#,
        vec![r#""a""#; MAX_ARGV + 1].join(",")
    );
    assert!(parse_request(many.as_bytes()).is_err());
}

#[test]
fn client_outcome_maps_status_to_exit_code() {
    let ok = client_outcome(Ok(Reply::new(ReplyStatus::Accepted, "done")));
    assert_eq!(ok, ("done".to_string(), EXIT_ACCEPTED));
    assert_eq!(
        client_outcome(Ok(Reply::new(ReplyStatus::Rejected, "no"))).1,
        EXIT_REJECTED
    );
    assert_eq!(
        client_outcome(Ok(Reply::new(ReplyStatus::Error, "bad"))).1,
        EXIT_ERROR
    );
    assert_eq!(
        client_outcome(Err(ClientError::Unreachable)).1,
        EXIT_UNREACHABLE
    );
    assert_eq!(client_outcome(Err(ClientError::Timeout)).1, EXIT_ERROR);
}

#[test]
fn mutex_second_acquire_reports_already_running() {
    let name = format!("Local\\{}", unique("mutex"));
    let first = acquire_mutex(&name).expect("first");
    assert!(matches!(first, Acquire::First(_)));
    let second = acquire_mutex(&name).expect("second");
    assert!(matches!(second, Acquire::AlreadyRunning));
    drop(first);
    // Once the only holder is gone the name is free again.
    assert!(matches!(
        acquire_mutex(&name).expect("third"),
        Acquire::First(_)
    ));
}

#[test]
fn pipe_name_cannot_be_claimed_twice() {
    let name = test_pipe_name("first");
    let first = create_pipe_instance(&name, &sid()).expect("first instance");
    assert!(
        create_pipe_instance(&name, &sid()).is_err(),
        "FILE_FLAG_FIRST_PIPE_INSTANCE must refuse a second creator"
    );
    drop(first);
}

#[test]
fn roundtrip_delivers_argv_and_returns_the_reply() {
    let name = test_pipe_name("roundtrip");
    let server = start(&name, Duration::from_secs(2), |args| {
        Reply::new(ReplyStatus::Accepted, args.join("|"))
    });
    let reply = forward(
        &name,
        &argv(&["--allow-local-automation", "search"]),
        fast_client(),
    )
    .expect("reply");
    assert_eq!(reply.status, ReplyStatus::Accepted);
    assert_eq!(reply.message, "--allow-local-automation|search");
    // The same instance serves a second client afterwards.
    let again = forward(&name, &argv(&[]), fast_client()).expect("second reply");
    assert_eq!(again.message, "");
    server.stop();
}

#[test]
fn oversize_frame_is_refused_without_reading_the_payload() {
    let name = test_pipe_name("oversize");
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let server = start(&name, Duration::from_secs(2), move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        Reply::new(ReplyStatus::Accepted, "")
    });
    let pipe = connect_client(&name, Duration::from_millis(1500)).expect("connect");
    let deadline = Instant::now() + Duration::from_millis(1500);
    write_all(pipe.raw(), &(MAX_FRAME as u32 + 1).to_le_bytes(), deadline).expect("header");
    let payload = read_frame(pipe.raw(), deadline).ok().expect("reply frame");
    let reply: Reply = serde_json::from_slice(&payload).unwrap();
    assert_eq!(reply.status, ReplyStatus::Error);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "handler must not run");
    drop(pipe);
    server.stop();
}

#[test]
fn garbage_payload_gets_an_error_reply_and_never_reaches_the_handler() {
    let name = test_pipe_name("garbage");
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let server = start(&name, Duration::from_secs(2), move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        Reply::new(ReplyStatus::Accepted, "")
    });
    let pipe = connect_client(&name, Duration::from_millis(1500)).expect("connect");
    let deadline = Instant::now() + Duration::from_millis(1500);
    let junk = b"{{{ definitely not json";
    let mut frame = (junk.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(junk);
    write_all(pipe.raw(), &frame, deadline).expect("write");
    let payload = read_frame(pipe.raw(), deadline).ok().expect("reply frame");
    let reply: Reply = serde_json::from_slice(&payload).unwrap();
    assert_eq!(reply.status, ReplyStatus::Error);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(pipe);
    server.stop();
}

#[test]
fn stalled_client_is_dropped_and_the_next_client_is_served() {
    let name = test_pipe_name("stall");
    let server = start(&name, Duration::from_millis(300), |_| {
        Reply::new(ReplyStatus::Accepted, "served")
    });
    // Connects, then says nothing.
    let silent = connect_client(&name, Duration::from_millis(1500)).expect("connect");
    std::thread::sleep(Duration::from_millis(600));
    drop(silent);
    let reply = forward(&name, &argv(&["x"]), fast_client()).expect("served after stall");
    assert_eq!(reply.message, "served");
    server.stop();
}

#[test]
fn client_times_out_when_the_server_never_answers() {
    let name = test_pipe_name("slow");
    let server = start(&name, Duration::from_secs(5), |_| {
        std::thread::sleep(Duration::from_millis(1200));
        Reply::new(ReplyStatus::Accepted, "late")
    });
    let config = ClientConfig {
        connect_timeout: Duration::from_millis(1500),
        io_timeout: Duration::from_millis(250),
    };
    let started = Instant::now();
    let result = forward(&name, &argv(&["x"]), config);
    assert!(matches!(result, Err(ClientError::Timeout)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_millis(1100),
        "timeout must be bounded"
    );
    server.stop();
}

#[test]
fn unreachable_pipe_fails_fast_with_unreachable() {
    let name = test_pipe_name("absent");
    let config = ClientConfig {
        connect_timeout: Duration::from_millis(300),
        io_timeout: Duration::from_millis(300),
    };
    let started = Instant::now();
    let result = forward(&name, &argv(&["x"]), config);
    assert!(
        matches!(result, Err(ClientError::Unreachable)),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_millis(1500));
    assert_eq!(client_outcome(result).1, EXIT_UNREACHABLE);
}

#[test]
fn second_instance_flow_forwards_to_the_first() {
    // Mutex + pipe together, the way `enter` uses them, with test names.
    let mutex_name = format!("Local\\{}", unique("flow"));
    let pipe_name = test_pipe_name("flow");
    let first = acquire_mutex(&mutex_name).expect("first");
    assert!(matches!(first, Acquire::First(_)));
    let server = start(&pipe_name, Duration::from_secs(2), |args| {
        Reply::new(ReplyStatus::Accepted, format!("got {}", args.len()))
    });

    assert!(matches!(
        acquire_mutex(&mutex_name).expect("second"),
        Acquire::AlreadyRunning
    ));
    let (message, code) = client_outcome(forward(&pipe_name, &argv(&["a", "b"]), fast_client()));
    assert_eq!((message.as_str(), code), ("got 2", EXIT_ACCEPTED));
    server.stop();
}

#[test]
fn server_survives_a_client_that_connected_and_left_before_it_started() {
    // H3: the instance exists (claimed early in main) but the server thread has
    // not started; a client connects and times out/closes in that window.
    let name = test_pipe_name("early-client");
    let pipe = create_pipe_instance(&name, &sid()).expect("pipe");
    let early = connect_client(&name, Duration::from_millis(1500)).expect("early client");
    drop(early); // ConnectNamedPipe will now fail with ERROR_NO_DATA / report a dead client

    let server = PipeServer::start(
        pipe,
        Arc::new(|_| Reply::new(ReplyStatus::Accepted, "alive")),
        ServerConfig {
            io_timeout: Duration::from_secs(1),
        },
    )
    .expect("server");
    // Several clients in a row must all be served: the loop did not exit.
    for _ in 0..3 {
        let reply = forward(&name, &argv(&["x"]), fast_client()).expect("served");
        assert_eq!(reply.message, "alive");
    }
    server.stop();
}

#[test]
fn mutex_with_a_deny_dacl_is_treated_as_an_existing_instance() {
    // H4: an elevated first instance's mutex that excludes this token.
    let name = format!("Local\\{}", unique("deny"));
    let held = acquire_mutex_with_sddl(&name, Some("D:(D;;GA;;;WD)")).expect("create");
    assert!(matches!(held, Acquire::First(_)));
    let error = match acquire_mutex(&name) {
        Err(error) => error,
        Ok(_) => panic!("opening a deny-DACL mutex must fail"),
    };
    assert_eq!(error.raw_os_error(), Some(5), "ERROR_ACCESS_DENIED");
    assert_eq!(
        mutex_failure_policy(&error, || panic!("no probe needed for ACCESS_DENIED")),
        MutexFailure::AlreadyRunning
    );
}

#[test]
fn other_mutex_failures_fail_closed_unless_the_pipe_answers() {
    let weird = io::Error::from_raw_os_error(1450);
    assert_eq!(
        mutex_failure_policy(&weird, || false),
        MutexFailure::FailClosed
    );
    assert_eq!(
        mutex_failure_policy(&weird, || true),
        MutexFailure::AlreadyRunning
    );
}

#[test]
fn production_mutex_dacl_grants_the_current_user_and_is_openable_by_it() {
    let sddl = instance_mutex_sddl(&sid());
    assert_eq!(sddl, format!("D:(A;;GA;;;{})", sid()));
    let name = format!("Local\\{}", unique("userdacl"));
    let first = acquire_mutex_with_sddl(&name, Some(&sddl)).expect("first");
    assert!(matches!(first, Acquire::First(_)));
    assert!(matches!(
        acquire_mutex_with_sddl(&name, Some(&sddl)).expect("second"),
        Acquire::AlreadyRunning
    ));
}

fn takeover_names(tag: &str) -> InstanceNames {
    InstanceNames {
        mutex: format!("Local\\{}", unique(tag)),
        pipe: test_pipe_name(tag),
    }
}

fn quick_takeover(budget_ms: u64) -> TakeoverConfig {
    TakeoverConfig {
        budget: Duration::from_millis(budget_ms),
        pause: Duration::from_millis(20),
        first_connect: Duration::from_millis(150),
        retry_connect: Duration::from_millis(50),
    }
}

#[test]
fn takeover_with_an_absent_pipe_and_a_held_mutex_ends_at_the_deadline() {
    // R2: the old instance's mutex is held but nothing answers on the pipe.
    let names = takeover_names("hold");
    let sddl = instance_mutex_sddl(&sid());
    let held = acquire_mutex_with_sddl(&names.mutex, Some(&sddl)).expect("hold");
    assert!(matches!(held, Acquire::First(_)));

    let started = Instant::now();
    let result = forward_or_take_over_core(&argv(&["x"]), &names, &sddl, quick_takeover(600));
    let elapsed = started.elapsed();

    assert!(matches!(
        result,
        TakeoverResult::Done(Err(ClientError::Unreachable))
    ));
    assert!(
        elapsed >= Duration::from_millis(500),
        "waited the budget: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(1500),
        "but not much longer: {elapsed:?}"
    );
}

#[test]
fn takeover_becomes_primary_when_the_old_instance_frees_the_mutex_in_time() {
    let names = takeover_names("free");
    let sddl = instance_mutex_sddl(&sid());
    let held = acquire_mutex_with_sddl(&names.mutex, Some(&sddl)).expect("hold");
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        drop(held);
    });
    let result = forward_or_take_over_core(&argv(&["x"]), &names, &sddl, quick_takeover(3000));
    releaser.join().unwrap();
    assert!(matches!(result, TakeoverResult::Primary(_)));
}

#[test]
fn takeover_never_starts_a_shell_after_the_deadline() {
    // The mutex frees only after the budget: the relaunch has already failed.
    let names = takeover_names("late");
    let sddl = instance_mutex_sddl(&sid());
    let held = acquire_mutex_with_sddl(&names.mutex, Some(&sddl)).expect("hold");
    let result = forward_or_take_over_core(&argv(&["x"]), &names, &sddl, quick_takeover(300));
    drop(held); // too late
    assert!(matches!(result, TakeoverResult::Done(_)));
}

#[test]
fn takeover_reports_an_exiting_instance_after_the_budget() {
    let names = takeover_names("exiting");
    let sddl = instance_mutex_sddl(&sid());
    let _held = acquire_mutex_with_sddl(&names.mutex, Some(&sddl)).expect("hold");
    let server = start(&names.pipe, Duration::from_secs(1), |_| {
        Reply::new(ReplyStatus::Exiting, "exiting")
    });
    let result = forward_or_take_over_core(&argv(&["x"]), &names, &sddl, quick_takeover(400));
    match result {
        TakeoverResult::Done(Ok(reply)) => assert_eq!(reply.status, ReplyStatus::Exiting),
        other => panic!(
            "unexpected: {}",
            matches!(other, TakeoverResult::Primary(_))
        ),
    }
    server.stop();
}

#[test]
fn a_protocol_error_from_a_dying_primary_is_retried_but_a_timeout_is_not() {
    assert!(takeover_is_retryable(&Err(ClientError::Protocol(
        "pipe closed".into()
    ))));
    assert!(takeover_is_retryable(&Err(ClientError::Unreachable)));
    assert!(takeover_is_retryable(&Ok(Reply::new(
        ReplyStatus::Exiting,
        ""
    ))));
    assert!(!takeover_is_retryable(&Err(ClientError::Timeout)));
    assert!(!takeover_is_retryable(&Err(ClientError::TooLarge)));
    assert!(!takeover_is_retryable(&Ok(Reply::new(
        ReplyStatus::Accepted,
        ""
    ))));
    assert!(!takeover_is_retryable(&Ok(Reply::new(
        ReplyStatus::Rejected,
        ""
    ))));
}

#[test]
fn exiting_reply_maps_to_a_retryable_error_code() {
    let (message, code) = client_outcome(Ok(Reply::new(ReplyStatus::Exiting, "bye")));
    assert_eq!((message.as_str(), code), ("bye", EXIT_ERROR));
}

#[test]
fn client_requires_the_server_to_belong_to_the_current_user() {
    let me = Some("S-1-5-21-1-2-3-1001");
    assert!(server_owner_ok(me, me));
    assert!(!server_owner_ok(Some("S-1-5-21-1-2-3-1002"), me));
    assert!(!server_owner_ok(None, me));
    assert!(!server_owner_ok(me, None));
    // The real test servers run as this user, so the real check passes.
    assert!(server_owner_ok(
        win::current_user_sid_string().as_deref(),
        win::current_user_sid_string().as_deref()
    ));
}

#[test]
fn reply_text_is_stripped_of_terminal_control_sequences() {
    let hostile = "ok\u{1b}[2J\u{1b}]0;pwned\u{7}\rfine\nsecond line";
    let cleaned = sanitize_message(hostile);
    assert!(!cleaned.contains('\u{1b}'));
    assert!(!cleaned.contains('\u{7}'));
    assert!(!cleaned.contains('\r'));
    assert!(cleaned.contains("second line"), "newlines survive");
    let long = "x".repeat(10_000);
    assert_eq!(sanitize_message(&long).len(), 2000);
    let (printed, _) = client_outcome(Ok(Reply::new(ReplyStatus::Accepted, hostile)));
    assert!(!printed.contains('\u{1b}'));
}

#[test]
fn forwarding_status_is_unavailable_until_a_server_runs() {
    // Unit tests never call start_server, so the global must read unavailable.
    assert_eq!(forwarding_status(), "unavailable");
}
