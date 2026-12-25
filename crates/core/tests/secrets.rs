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
