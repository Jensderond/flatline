//! Passwords and tokens in addresses don't get out of a trace.

mod common;

use common::request;
use flatline_core::Kind;
use serde_json::json;

const LOGIN: &str = "https://me:hunter2@api.example";

#[test]
fn a_password_in_an_address_is_nowhere_in_the_result() {
    let mut r = request(|r| {
        for (failure, ms) in [(None, 300.0), (Some(format!("cURL error 7 for {LOGIN}/b")), 5.0)] {
            let call = r.http(&format!("{LOGIN}/{ms}?page=2&token=abc"), ms, None);
            if let Some(failure) = failure {
                r.fail(call, &failure);
            }
        }
        r.http("me:hunter2@bare.example/c", 300.0, Some(200));
        r.span(&format!("fetch {LOGIN}"), 1, r.now(), &[]);
        let query = r.query(&format!("insert into log values ('{LOGIN}?api_key=abc')"), 60.0);
        r.fail(query, &format!("Too long: {LOGIN}/?signature=abc"));
        let span = r.span("GET /", 2, 0.0, &[]);
        r.edit(span)["events"] = json!([{ "name": "exception", "attributes": common::attributes(&[
            ("exception.type", json!("RuntimeException")),
            ("exception.message", json!(format!("No answer from {LOGIN}/?password=abc"))),
            ("exception.stacktrace", json!(format!("#0 /app/a.php(3): get('{LOGIN}')"))),
        ]) }]);
    });
    r.path = "/reset?email=x&token=abc".into();
    let analysis = r.analyze();
    let kinds: Vec<Kind> = analysis.findings.iter().map(|finding| finding.kind).collect();
    for kind in [Kind::Error, Kind::FailedHttpCall, Kind::SlowHttpCall, Kind::SlowQuery] {
        assert!(kinds.contains(&kind), "{kind:?} is missing in {kinds:?}");
    }
    let everything = serde_json::to_string(&analysis).unwrap();
    assert!(everything.contains("api.example") && everything.contains("bare.example"));
    assert!(!everything.contains("hunter2"), "{everything}");

    for finding in &analysis.findings {
        assert!(!finding.prompt.contains("abc"), "{}", finding.prompt);
        assert!(finding.prompt.contains("?email=x&token=***"), "{}", finding.prompt);
    }
}

/// All prompts of a page that has this text everywhere that a trace can have one.
fn prompts_with(text: &str) -> String {
    let mut r = request(|r| {
        r.php(150.0);
        r.span(&format!("fetch {text}"), 1, r.now() - 5.0, &[]);
        r.php(150.0);
        r.http(text, 300.0, Some(200));
        let call = r.http("https://api.example/", 300.0, None);
        r.fail(call, &format!("cURL error 7 for {text}"));
        let query = r.query(&format!("insert into log values ('{text}')"), 90.0);
        r.fail(query, "Too long");
        r.query(&format!("select '{text}' from t"), 90.0);
        r.lookups(text, 300, 30.0);
        let span = r.span("GET /", 2, 0.0, &[]);
        r.edit(span)["events"] = json!([{ "name": "exception", "attributes": common::attributes(&[
            ("exception.type", json!("RuntimeException")),
            ("exception.message", json!(format!("No answer from {text} now"))),
            ("exception.stacktrace", json!(format!("#0 /app/a.php(3): get('{text}')"))),
        ]) }]);
    });
    r.path = format!("/p?u={text}");
    let findings = r.analyze().findings.into_iter();
    let prompts: Vec<String> = findings.map(|finding| finding.prompt).collect();
    assert!(prompts.len() >= 6, "{}", prompts.len());
    prompts.join("\n")
}

#[test]
fn no_place_in_a_prompt_has_a_secret() {
    for text in [
        "https://api.example/a?token=SEKRET",
        "https://api.example/a?next=https%3A%2F%2Fx.example%2F%3Ftoken%3DSEKRET%26b%3D1",
        "https://api.example/a?next=https%253A%252F%252Fx.example%252F%253Ftoken%253DSEKRET",
        "https://api.example/a?x=1&amp;token=SEKRET",
        r"https://api.example/a?x=1\u0026token=SEKRET",
        "https://api.example/cb#access_token=SEKRET",
        "https://api.example/a?code=SEKRET&state=x",
        "https://api.example/a?token=ab'SEKRET",
        "https://api.example/a?proxy=http%3A%2F%2Fme%3ASEKRET%40p.example",
        "https://api.example/a?proxy=http%253A%252F%252Fme%253ASEKRET%2540p.example",
        "https://me:a/SEKRET@api.example/a",
        r"https:\u002F\u002Fme:SEKRET@api.example",
        r#"{"user":"me","password":"SEKRET"}"#,
        "Authorization: Bearer SEKRET",
        "mysql:host=db;user=me;password=SEKRET",
        "https://api.example/reset-password/SEKRET?email=a",
    ] {
        let prompts = prompts_with(text);
        let leak = prompts.lines().find(|line| line.contains("SEKRET"));
        assert!(leak.is_none(), "{text}: {leak:?}");
    }
}

#[test]
fn a_prompt_says_what_was_left_out() {
    let prompt = |path: &str, sql: &str| {
        let mut r = request(|r| {
            r.query(sql, 90.0);
        });
        r.path = path.into();
        r.analyze().findings.remove(0).prompt
    };
    const LEFT_OUT: &str = "Flatline left out what looks like a password";
    let whole = prompt("/a?page=2", "select 1 from t");
    assert!(!whole.contains(LEFT_OUT) && whole.contains("the address of the page in the block, quoted"));
    let in_sql = prompt("/a?page=2", "select 1 from t where token = 'abc'");
    assert!(in_sql.contains(LEFT_OUT) && in_sql.contains("the address of the page in the block, quoted"));
    let in_page = prompt("/a?token=abc", "select 1 from t");
    assert!(
        in_page.contains(LEFT_OUT) && in_page.contains("doesn’t work as it is"),
        "{in_page}"
    );
    assert!(!in_page.contains("quoted for the shell"));
}
