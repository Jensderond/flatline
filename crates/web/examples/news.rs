//! Prints what the server would send for a made-up situation, to look at the page without Docker and Jaeger:
//! `STATE=jaeger-silent cargo run -p flatline-web --example news`. The names are in `crates/ui/examples/demo/states.rs`.

#[path = "../../ui/examples/demo/data.rs"]
mod data;
#[path = "../../ui/examples/demo/recorder.rs"]
mod recorder;
#[path = "../../ui/examples/demo/sql.rs"]
mod sql;
#[path = "../../ui/examples/demo/states.rs"]
mod states;

fn main() {
    let now = std::time::UNIX_EPOCH.elapsed().expect("the clock is right").as_millis();
    let snapshot = match std::env::var("STATE") {
        Ok(name) => states::snapshot(&name, now as u64)
            .unwrap_or_else(|| panic!("no such state. There are: {}", states::NAMES.join(", "))),
        Err(_) => data::snapshot(now as u64),
    };
    let news = flatline_web::Sent::default().news(&snapshot);
    println!("{}", serde_json::to_string(&news).expect("it can be written"));
}
