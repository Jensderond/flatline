//! As many requests as the list keeps, with very large ones between the small ones.

use std::sync::Arc;

use flatline_core::{Analysis, Framework, Site};

use crate::recorder::Recorder;
use crate::{data, sql};

/// As many as the list keeps.
pub const LISTED: usize = 100;

/// A page with a loop of this many rows, with three queries and a template each.
fn large(seed: u32, at: u64, rows: usize) -> Arc<Analysis> {
    let mut r = Recorder::new(seed, at);
    r.template("shop/index.twig", |r| {
        for i in 0..rows {
            r.template("_components/product.twig", |r| {
                r.query(sql::ASSET, 0.6);
                r.query(sql::TRANSFORM, 0.4);
                r.query(&format!("SELECT * FROM `prices` WHERE `id` = {i}"), 0.3);
                r.php(if i % 50 == 0 { 5.0 } else { 0.3 });
            });
        }
    });
    let site = Site {
        name: "my-shop".into(),
        framework: Framework::Craft,
    };
    let path = format!("/shop/{}", ["chairs", "tables", "lamps", "rugs"][seed as usize % 4]);
    Arc::new(Analysis::new(&r.finish("GET", &path, 200), &site))
}

/// Newest first: each fifth one is very large, with 3,000 to 10,000 spans.
pub fn requests(count: usize, now_ms: u64) -> Vec<Arc<Analysis>> {
    let mut all = Vec::new();
    for round in 0.. {
        let now = now_ms - round * 2_000_000;
        for small in data::snapshot(now).requests {
            if all.len() % 5 == 2 {
                let seed = 1000 + all.len() as u32;
                let rows = [750, 1000, 1250, 2500][all.len() / 5 % 4];
                all.push(large(seed, small.request.started_at_ms + 1, rows));
            }
            all.push(small);
            if all.len() >= count {
                all.truncate(count);
                return all;
            }
        }
    }
    unreachable!("there are always more")
}
