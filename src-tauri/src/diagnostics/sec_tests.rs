//! SEC-10 acceptance. Seam (RED until implemented):
//!
//! ```ignore
//! /// Pure, idempotent. Secret values become `***`; everything else is untouched.
//! pub(crate) fn mask_command_line(text: &str) -> String;
//! ```
//! `redact_text` (diagnostics export / panic payloads) must also mask these secrets.
use super::*;

const TABLE: &[(&str, &str)] = &[
    ("app.exe --password=hunter2", "app.exe --password=***"),
    (
        "app.exe --password hunter2 --verbose",
        "app.exe --password *** --verbose",
    ),
    ("app.exe --PASSWORD=hunter2", "app.exe --PASSWORD=***"),
    ("app.exe --token abc123", "app.exe --token ***"),
    ("app.exe --token=abc123", "app.exe --token=***"),
    ("app.exe --api-key=k-1", "app.exe --api-key=***"),
    ("app.exe --api-key k-1", "app.exe --api-key ***"),
    ("app.exe --apikey=k-1", "app.exe --apikey=***"),
    ("app.exe --secret s3", "app.exe --secret ***"),
    ("app.exe --secret=s3", "app.exe --secret=***"),
    (
        "app.exe --client-secret s3 --x 1",
        "app.exe --client-secret *** --x 1",
    ),
    ("app.exe --client-secret=s3", "app.exe --client-secret=***"),
    (
        "curl -H Authorization: Bearer abc.def.ghi",
        "curl -H Authorization: Bearer ***",
    ),
    (
        "curl -H Authorization: Basic dXNlcjpwdw==",
        "curl -H Authorization: Basic ***",
    ),
    (
        "curl https://user:pass@example.com/path?q=1",
        "curl https://user:***@example.com/path?q=1",
    ),
    (
        "git clone https://me:tok_en@host.test/r.git",
        "git clone https://me:***@host.test/r.git",
    ),
    ("run.exe DB_PASSWORD=abc", "run.exe DB_PASSWORD=***"),
    (
        "run.exe API_TOKEN=abc OTHER=ok",
        "run.exe API_TOKEN=*** OTHER=ok",
    ),
    ("run.exe MY_SECRET=abc", "run.exe MY_SECRET=***"),
    ("run.exe APIKEY=abc", "run.exe APIKEY=***"),
    ("run.exe api_key=abc", "run.exe api_key=***"),
];

const UNTOUCHED: &[&str] = &[
    "",
    r#""C:\Program Files\nodejs\node.exe" --max-old-space-size=4096 build.js"#,
    "server.exe -p 8080 --port 3000",
    "mysql -p hunter",
    "app.exe --user bob --host example.com",
    "curl https://user@example.com/path",
    "curl https://example.com/a:b@c",
    r"C:\tools\app.exe PATH=C:\bin --flag=value",
    "app.exe --passwords-file list.txt",
];

#[test]
fn mask_command_line_masks_secret_values_and_keeps_the_rest() {
    for (input, expected) in TABLE {
        assert_eq!(mask_command_line(input), *expected, "input: {input}");
    }
}

#[test]
fn mask_command_line_leaves_non_secret_text_untouched() {
    for input in UNTOUCHED {
        assert_eq!(mask_command_line(input), *input, "input: {input}");
    }
}

#[test]
fn mask_command_line_hides_quoted_secret_values_entirely() {
    for input in [
        r#"app.exe --password="hunter two" --x"#,
        r#"app.exe --token 'hunter two' --x"#,
    ] {
        let masked = mask_command_line(input);
        assert!(!masked.contains("hunter"), "{masked}");
        assert!(!masked.contains("two"), "{masked}");
        assert!(
            masked.contains("***") && masked.ends_with("--x"),
            "{masked}"
        );
    }
}

#[test]
fn mask_command_line_is_idempotent() {
    for (input, _) in TABLE {
        let once = mask_command_line(input);
        assert_eq!(mask_command_line(&once), once, "input: {input}");
    }
    for input in UNTOUCHED {
        let once = mask_command_line(input);
        assert_eq!(mask_command_line(&once), once);
    }
}

#[test]
fn diagnostics_export_redaction_masks_command_line_secrets() {
    for (input, _) in TABLE {
        let text = format!("spawn failed: {input}");
        let redacted = redact_text(&text);
        for secret in [
            "hunter2",
            "abc123",
            "k-1",
            "s3",
            "abc.def.ghi",
            "dXNlcjpwdw==",
            "pass@",
            "tok_en",
            "=abc",
        ] {
            if input.contains(secret) {
                assert!(
                    !redacted.contains(secret),
                    "leaked {secret:?} from {input:?}: {redacted}"
                );
            }
        }
    }
    assert!(redact_text("Authorization: Bearer abc.def")
        .to_ascii_lowercase()
        .contains("bearer"));
    assert!(!redact_text("Authorization: Bearer abc.def").contains("abc.def"));
}

#[test]
fn diagnostics_field_redaction_masks_command_line_secrets_in_values() {
    let mut fields = Map::new();
    fields.insert(
        "cmd".to_string(),
        Value::String("svc.exe --token=abc123 --port 80".to_string()),
    );
    let redacted = redact_fields(fields);
    let text = redacted["cmd"].as_str().unwrap();
    assert!(!text.contains("abc123"), "{text}");
    assert!(text.contains("--port"), "{text}");
}

/// (input, secret value that must disappear, exact expected output)
const REVIEW_TABLE: &[(&str, &str, &str)] = &[
    (
        "java -Dspring.datasource.password=hunterd1 -jar app.jar",
        "hunterd1",
        "java -Dspring.datasource.password=*** -jar app.jar",
    ),
    (
        r#"docker run -e "DB_PASSWORD=hunterd2" img"#,
        "hunterd2",
        r#"docker run -e "DB_PASSWORD=***" img"#,
    ),
    (
        "run.exe 'TOKEN=hunterd3'",
        "hunterd3",
        "run.exe 'TOKEN=***'",
    ),
    (
        "tool.exe -Password hunterd4 -x",
        "hunterd4",
        "tool.exe -Password *** -x",
    ),
    (
        "tool.exe -Token hunterd5",
        "hunterd5",
        "tool.exe -Token ***",
    ),
    (
        "tool.exe /password:hunterd6 /y",
        "hunterd6",
        "tool.exe /password:*** /y",
    ),
    (
        "tool.exe /token:hunterd7",
        "hunterd7",
        "tool.exe /token:***",
    ),
    (
        "curl https://h/p?token=hunterd8&x=1",
        "hunterd8",
        "curl https://h/p?token=***&x=1",
    ),
];

const REVIEW_FALSE_POSITIVES: &[&str] = &[
    "run.exe passed=3",
    "run.exe bypass=1",
    "run.exe authors=me",
    "run.exe authorized=true",
    "run.exe token_count=5",
];

#[test]
fn review_masker_rows_mask_secret_shapes() {
    for (input, secret, expected) in REVIEW_TABLE {
        let masked = mask_command_line(input);
        assert!(
            !masked.contains(secret),
            "leaked {secret} from {input}: {masked}"
        );
        assert_eq!(masked, *expected, "input: {input}");
        assert_eq!(mask_command_line(&masked), masked, "idempotent: {input}");
    }
}

#[test]
fn review_masker_false_positive_guards_stay_unchanged() {
    for input in REVIEW_FALSE_POSITIVES {
        assert_eq!(mask_command_line(input), *input, "input: {input}");
        assert_eq!(mask_command_line(&mask_command_line(input)), *input);
    }
}

#[test]
fn final_round_masker_rows() {
    for (input, secret, expected) in [
        (
            "psql.exe PGPASSWORD=hunterf1 -h x",
            "hunterf1",
            "psql.exe PGPASSWORD=*** -h x",
        ),
        (
            "run.exe MYSQLPASSWORD=hunterf2",
            "hunterf2",
            "run.exe MYSQLPASSWORD=***",
        ),
        (
            "run.exe GITHUBTOKEN=hunterf3",
            "hunterf3",
            "run.exe GITHUBTOKEN=***",
        ),
        (
            "java -dkey.password=hunterf4 -jar a.jar",
            "hunterf4",
            "java -dkey.password=*** -jar a.jar",
        ),
    ] {
        let masked = mask_command_line(input);
        assert!(!masked.contains(secret), "leaked {secret}: {masked}");
        assert_eq!(masked, expected, "input: {input}");
        assert_eq!(mask_command_line(&masked), masked, "idempotent: {input}");
    }
    for input in [
        "run.exe bypass=1",
        "run.exe passed=3",
        "run.exe PGPASSWORD_FILE_COUNT=1 bypass=1 passed=3",
    ] {
        let masked = mask_command_line(input);
        if input.contains("PGPASSWORD_FILE") {
            assert!(
                masked.contains("bypass=1") && masked.contains("passed=3"),
                "{masked}"
            );
        } else {
            assert_eq!(masked, input);
        }
        assert_eq!(mask_command_line(&masked), masked);
    }
}
