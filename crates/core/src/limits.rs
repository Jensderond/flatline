//! Every threshold of the analysis. Change them here and nowhere else. Only what makes repeats a loop is in `loops.rs`
//! and `intervals::bursts`, because that has to be the same as in the add-on's `analyze.php`.

use std::time::Duration;

/// The same statement this often in a row is an N+1, spread out it is a repeated query.
pub const REPEATED_QUERY: usize = 10;
/// Exactly the same SQL text, without placeholders.
pub const DUPLICATE_QUERY: usize = 2;
pub const SLOW_QUERY_MS: f64 = 50.0;
/// A template's own time, without its queries, HTTP calls and file lookups.
pub const SLOW_TEMPLATE_MS: f64 = 50.0;
pub const TEMPLATE_RENDERS: usize = 20;
/// This many of the templates that took the most time are listed, also when none of them is a finding.
pub const TEMPLATES_LISTED: usize = 15;
pub const FILE_LOOKUPS: usize = 200;
pub const LOOKUPS_OF_ONE_PATH: usize = 10;
/// One template reads files that it had already read, this many times in all.
pub const READ_AGAIN: usize = 10;
pub const SLOW_HTTP_MS: f64 = 200.0;
pub const UNEXPLAINED_MS: f64 = 100.0;
/// Of HTML, before compression. Most pages have 20 to 200 kB.
pub const LARGE_PAGE_BYTES: u64 = 500_000;

/// A finding asks for attention (red) from this share of the request and this much time on.
pub const ALARM_SHARE: f64 = 0.15;
pub const ALARM_MS: f64 = 100.0;

/// Statements run in one loop when at least this part of the runs of both follows the same pattern.
pub const SAME_LOOP_ROUNDS: f64 = 0.8;
/// A statement can run up to this many times in each round of a loop.
pub const RUNS_PER_ROUND: usize = 5;

/// The findings of a template that renders this often stand together: it renders in a loop.
pub const GROUP_RENDERS: usize = 10;
/// From this part on, something that also happens elsewhere counts as happening in one template.
pub const MOSTLY: f64 = 0.8;

/// Other work runs at the same time when it covers more than this part of a query, call or loop.
pub const COMPANY: f64 = 0.05;
/// A gap mentions file lookups when they can be more than this part of it.
pub const LOOKUPS_IN_GAP: f64 = 0.05;

/// A PHP function is only shown with this many samples and this part of a load: fewer say nothing.
pub const FEWEST_SAMPLES: usize = 4;
pub const LEAST_OF_LOAD: f64 = 0.02;
/// A function with this part of the samples is the page itself, under whatever name.
pub const WHOLE_PAGE: f64 = 0.95;
/// It gets no line when what it calls has this part of its time.
pub const EXPLAINED: f64 = 0.5;
/// How many levels of what a function calls the text shows below it.
pub const FUNCTION_LEVELS: usize = 2;
/// Time between two samples. With less the add-on loses a part of the traces.
pub const USUAL_INTERVAL_MS: f64 = 10.0;
/// With fewer loads than this the small functions are a guess.
pub const SAMPLED_LOADS: usize = 20;
/// A request has no samples in its first milliseconds, so one that is quicker than this has few or none.
pub const SAMPLED_FROM_MS: f64 = 40.0;

/// As many traces as the add-on lets Jaeger keep, and as many as Flatline reads of them when it starts.
pub const KEPT: usize = 100;
/// A project can let Jaeger keep more. So many requests, without what they did, is as far as the commands look back.
pub const LOOKED_BACK: usize = 1000;
pub const AT_START: usize = 20;
/// A trace with more spans than this isn't read. Jaeger copies the whole trace for every question about it, and one of
/// 650,000 spans, which a queue that runs over the web can make, keeps it busy for seconds.
pub const LARGEST: usize = 50_000;
/// How long one that is still growing isn't counted again.
pub const COUNTED: Duration = Duration::from_secs(300);

/// PHP waits for one query or HTTP call of at least this long.
pub const WAITING_MS: f64 = 50.0;
/// Points of the heartbeat over the length of the request.
pub const HEARTBEAT_POINTS: usize = 1000;

/// In compare, a finding is only gone when less than this part of it is left, and only new when less than this part was
/// there before.
pub const STILL_THERE: f64 = 0.5;
/// Otherwise it changed when its cost moved by at least this share and this much time.
pub const CHANGED_SHARE: f64 = 0.25;
pub const CHANGED_MS: f64 = 20.0;
/// Less time will do when its count moved along with its time, by at least that share and this much: counts have no noise.
pub const CHANGED_COUNT: f64 = 5.0;
/// Findings with other SQL or another name can only be the same problem when neither takes more than this many times as
/// long as the other.
pub const COMPARABLE: f64 = 2.0;
/// A finding that got this much worse asks for attention.
pub const MUCH_WORSE_SHARE: f64 = 0.5;
/// Below this share or this much time two requests are "about as fast", when a finding explains the difference.
pub const ABOUT_AS_FAST: f64 = 0.1;
pub const ABOUT_AS_FAST_MS: f64 = 5.0;
/// The same when no finding explains it: then it is more likely to be noise.
pub const UNEXPLAINED_SHARE: f64 = 0.25;
pub const UNEXPLAINED_DIFFERENCE_MS: f64 = 25.0;
/// Below this difference a figure in the comparison is "the same".
pub const SAME_FIGURE: f64 = 0.01;

/// Unchanged code loaded twice, one after the other, seemed faster or slower on 1 page in 10, but by this much on less than
/// 1 in 100.
pub const BEYOND_DRIFT: f64 = 0.25;
/// Loading two versions in turns: with fewer rounds than this they agree too often by chance. With 6 that is once in 32 times.
pub const ROUNDS: usize = 6;
/// Two sides that were loaded by hand are in turns when they are no further apart than this part of all their loads, on average.
/// One after the other is half of them.
pub const SAME_MOMENT: f64 = 0.1;
