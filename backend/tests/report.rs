use hermes_analytics::report::{Snapshot, build};
use serde_json::{Value, json};
use std::collections::HashMap;

const NOW: f64 = 1780090000.0;

fn base() -> Snapshot {
    Snapshot {
        rows: vec![json!({
            "sid": "s:private",
            "parent": "",
            "kind": 0,
            "reason": "",
            "source": "desktop",
            "profile": "private-profile",
            "project": "private-project",
            "route": "private-route",
            "provider": "subscription-a",
            "vendor":"vendor-a",
            "mode": "subscription_included",
            "task": "main",
            "model": "gen-one",
            "start": 1780000000,
            "time": 1780000000,
            "end": null,
            "tools": 7,
            "uncached": 1000000,
            "read": 3000000,
            "write": 0,
            "output": 400000,
            "reasoning": 50000,
            "total": 4400000,
            "calls": 20,
            "timing": "estimated",
            "origin": "aggregate",
            "via": "id",
            "legacy": false,
            "estimate": "0.1234567890123456789"
        })],
        sources: vec![json!({"synced":NOW})],
        // Фиксированный прайс нужен только для сравнения с прежними числовыми примерами.
        config: json!({"period":"all","timezone":"UTC","interval":45,"catalog":[
          {"model":"gen-one","provider":"subscription-a","rates":["2","10","0.1","2.5"],"start":"2026-01-01","high":["4","15","0.2","5"],"threshold":280000,"version":"synthetic:primary"},
          {"model":"gen-two","provider":"subscription-a","aliases":["gen-two-extended"],"rates":["8","40","0.4","10"],"start":"2026-01-01","version":"synthetic:secondary"}
        ]}),
        ..Default::default()
    }
}

fn params(p: &[(&str, &str)]) -> HashMap<String, String> {
    p.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn get(d: &Snapshot, r: &str, p: &[(&str, &str)]) -> Value {
    build(d, r, &params(p), NOW).unwrap()
}

#[test]
fn cached_summary() {
    let d = base();
    let v = get(&d, "summary", &[]);
    let s = &v["summary"];
    assert_eq!(s["total"], 4400000);
    assert_eq!(s["input"], 4000000);
    assert_eq!(s["cache_hit"], 0.75);
    assert_eq!(s["api"], "6.3");
    assert_eq!(s["api_read"], "0.3");
    assert_eq!(s["average_cost"], "0.315");
    assert_eq!(s["estimate"], "0.1234567890123456789");
    assert!(s["actual"].is_null());
    assert_eq!(s["assumed_tier"], true);
}

fn change(v: &Value, patch: Value) -> Value {
    let mut x = v.clone();
    x.as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    x
}

fn plan() -> Snapshot {
    let mut d = base();
    d.rows[0] = change(
        &d.rows[0],
        json!({"model":"sample","uncached":120000000,"read":200000000,"output":17000000,"total":337000000}),
    );
    d.config["prices"] = json!([{"model":"sample","provider":"subscription-a","start":"2026-01-01","rates":["2","10","0.2","0"]},{"model":"sample","provider":"subscription-a","start":"2026-06-01","rates":["4","10","0.2","0"]}]);
    d.config["subscriptions"] = json!([{"name":"private-plan","provider":"subscription-a","mode":"subscription_included","fee":"90","extra":"10","start":"2026-05-15","next":"2026-06-15","account":"private-account"}]);
    d
}

#[test]
fn whole_cycle_is_independent_of_window() {
    let mut d = plan();
    d.rows.push(change(&d.rows[0], json!({"mode":"api"})));
    let v = get(
        &d,
        "economics",
        &[("period", "today"), ("project", "not-here")],
    );
    let b = &v["subscriptions"][0];
    assert_eq!(b["api"], "450");
    assert_eq!(b["api_read"], "40");
    assert_eq!(b["fee"], "100");
    assert_eq!(b["saving"], "350");
    assert_eq!(b["factor"], "4.5");
    assert!(b["reduction"].as_str().unwrap().starts_with("77.7777"));
    assert!(
        b["forecast"]
            .as_str()
            .unwrap()
            .parse::<rust_decimal::Decimal>()
            .unwrap()
            > 450.into()
    );
    assert_eq!(b["estimated_time"], true);
    assert_eq!(v["summary"]["total"], 0);
    let v = get(
        &d,
        "economics",
        &[
            ("period", "cycle"),
            ("subscription", "private-plan"),
            ("account", "private-account"),
        ],
    );
    assert_eq!(v["summary"]["api"], "450");
    assert_eq!(v["end"], "2026-06-15T00:00:00+00:00");
    let v = build(
        &d,
        "economics",
        &params(&[("prices", "current")]),
        1781000000.0,
    )
    .unwrap();
    assert_eq!(v["subscriptions"][0]["api"], "690");
    d.config["prices"] = json!([]);
    let v = get(&d, "economics", &[]);
    assert_eq!(v["subscriptions"][0]["total"], 337000000);
    assert!(v["subscriptions"][0]["saving"].is_null());
    assert_eq!(v["quality"]["unknown_prices"], json!(["sample"]));
    let duplicate = change(&d.config["subscriptions"][0], json!({"name":"other"}));
    d.config["subscriptions"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert_eq!(get(&d, "economics", &[])["subscriptions"][0]["total"], 0);
}

#[test]
fn usage_calendar_and_lineage() {
    let mut d = base();
    let parent = change(
        &d.rows[0],
        json!({"sid":"parent","reason":"compression","end":1780012800}),
    );
    let child = change(
        &parent,
        json!({
            "start": 1780012800,
            "time": 1780012800,
            "end": 1780012900,
            "sid": "child",
            "parent": "parent",
            "reason": "",
            "tools": 2
        }),
    );
    d.rows = vec![
        parent,
        child.clone(),
        change(&child, json!({"kind":2,"sid":"branch","project":"other"})),
        change(
            &child,
            json!({"kind":1,"sid":"worker","source":"subagent","included":true}),
        ),
    ];
    let v = get(
        &d,
        "usage",
        &[
            ("period", "custom"),
            ("from", "2026-05-28"),
            ("to", "2026-05-30"),
        ],
    );
    let s = &v["summary"];
    assert_eq!(s["created"], 2);
    assert_eq!(s["ended"], 2);
    assert_eq!(s["subagents"], 1);
    assert_eq!(s["technical"], 4);
    assert_eq!(s["sessions"], 2);
    assert_eq!(s["total"], 13200000);
    assert_eq!(s["tools"], 13);
    assert_eq!(s["projects_daily"], 1.0);
    assert_eq!(s["projects_active"], 1.5);
    assert_eq!(s["median_session"], 6600000.0);
    assert_eq!(v["daily"][2]["total"], 0);
    assert!(v["daily"][2]["api"].is_null());
    assert_eq!(v["quality"]["estimated_tokens"], 13200000);
    let v = get(
        &d,
        "usage",
        &[
            ("logical", "parent"),
            ("family", "gen"),
            ("vendor", "vendor-a"),
        ],
    );
    assert_eq!(v["summary"]["technical"], 2);
    d.config["timezone"] = json!("America/New_York");
    let v = get(
        &d,
        "usage",
        &[
            ("period", "custom"),
            ("from", "2026-03-08"),
            ("to", "2026-03-08"),
        ],
    );
    assert_eq!(v["start"], "2026-03-08T05:00:00+00:00");
    assert_eq!(v["end"], "2026-03-09T04:00:00+00:00");
    assert_eq!(v["daily"].as_array().unwrap().len(), 1);
}

#[test]
fn tables_and_numeric_order() {
    let mut d = base();
    let x = d.rows[0].clone();
    d.rows.push(change(
        &x,
        json!({"sid":"second","mode":"api","route":"company","model":"gen-two-extended"}),
    ));
    d.rows.push(change(
        &x,
        json!({"sid":"third","provider":"market","route":"proxy","model":"future"}),
    ));
    let v = get(&d, "providers", &[]);
    assert_eq!(v["count"], 2);
    assert_eq!(v["items"][0]["api"], "31.5");
    assert_eq!(v["items"][0]["share"], 2.0 / 3.0);
    assert_eq!(v["items"][0]["models"].as_array().unwrap().len(), 2);
    assert!(v["items"][1]["api"].is_null());
    assert!(v["summary"]["average_cost"].is_null());
    let v = get(
        &d,
        "models",
        &[
            ("sort", "api"),
            ("order", "asc"),
            ("offset", "1"),
            ("limit", "1"),
        ],
    );
    assert_eq!(v["count"], 3);
    assert_eq!(v["items"][0]["api"], "6.3");
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    for route in [
        "projects",
        "profiles",
        "sessions",
        "agents",
        "routes",
        "tasks",
        "daily",
        "pricing",
        "subscriptions",
    ] {
        let v = get(&d, route, &[]);
        assert_eq!(v["count"], v["items"].as_array().unwrap().len());
        assert!(v.get("daily").is_none());
    }
    assert_eq!(get(&d, "pricing", &[])["count"], 2);
    assert_eq!(get(&d, "sessions", &[])["items"][0]["role"], "main");
    for (k, v) in [
        ("limit", "0"),
        ("limit", "501"),
        ("offset", "-1"),
        ("sort", "sid"),
        ("prices", "old"),
        ("other", "oops"),
        ("period", "custom"),
    ] {
        assert!(build(&d, "daily", &params(&[(k, v)]), NOW).is_err());
    }
    assert!(build(&d, "missing", &params(&[]), NOW).is_err());
}

#[test]
fn overview_and_card_share_only_aggregates() {
    let mut d = base();
    d.rows.push(change(
        &d.rows[0],
        json!({"sid":"private-today","time":NOW,"start":NOW,"model":"future"}),
    ));
    let v = get(&d, "overview", &[("period", "today")]);
    assert_eq!(v["previous"]["api"], "6.3");
    assert_eq!(v["today"], 4400000);
    assert_eq!(v["month"], 8800000);
    assert_eq!(v["month_cost"], json!({"api":"6.3","priced":4400000}));
    assert!(v["today_cost"]["api"].is_null());
    assert!(v["choices"].get("sid").is_none());
    assert_eq!(v["choices"]["vendor"], json!(["vendor-a"]));
    let card = get(&d, "codexbar", &[]);
    assert!(!card.to_string().contains("private"));
    assert_eq!(
        card["daily"][0],
        json!({"date":"2026-05-28","total":4400000,"api":"6.3","priced":4400000})
    );
    assert_eq!(card["providers"][0]["total"], 8800000);
    assert_eq!(
        card["models"][0]["name"],
        "gen-one · subscription-a / subscription_included"
    );
    for (k, v) in [
        ("limit", "1"),
        ("provider", "subscription-a"),
        ("period", "cycle"),
        ("period", "custom"),
    ] {
        assert!(build(&d, "codexbar", &params(&[(k, v)]), NOW).is_err());
    }
    let card = get(&plan(), "codexbar", &[]);
    assert_eq!(card["subscriptions"][0]["saving"], "350");
    assert!(!card.to_string().contains("private"));
    d.sources.clear();
    let v = get(&d, "codexbar", &[]);
    assert_eq!(v["unavailable"], true);
    assert!(v.get("summary").is_none());
    assert!(get(&d, "overview", &[])["summary"]["total"].is_null());
}

#[test]
fn event_intervals_are_half_open_and_filtered() {
    let mut d = base();
    for (key, kind, t) in [
        ("a", "start", 0),
        ("a", "start", 1),
        ("a", "stop", 10),
        ("b", "start", 5),
        ("b", "stop", 15),
        ("c", "start", 15),
        ("c", "stop", 20),
        ("d", "stop", 22),
    ] {
        d.events
            .push(json!({"sid":"s:private","key":key,"kind":kind,"time":1780000000+t}));
    }
    d.events
        .push(json!({"sid":"s:other","key":"e","kind":"start","time":1780000000}));
    let v = get(&d, "agents", &[("project", "private-project")]);
    let p = &v["parallelism"];
    assert_eq!(p["peak"], 2);
    assert_eq!(p["paired"], 3);
    assert_eq!(p["unpaired"], 1);
    assert_eq!(p["active_average"], 1.25);
    let v = get(&d, "agents", &[("project", "absent")]);
    assert_eq!(v["parallelism"]["paired"], 0);
    assert!(v["parallelism"]["average"].is_null());
}

#[test]
fn diagnostics_and_catalog_boundaries() {
    let mut d = base();
    d.failed = true;
    d.audit = vec![json!({"at":NOW,"action":"sync"}); 82];
    d.config["catalog"] = json!([{"model":"sample","provider":"vendor-a","status":"catalog","rates":["1","2",null,null]}]);
    for route in ["diagnostics", "audit"] {
        let v = get(&d, route, &[]);
        assert_eq!(v["sources"], json!(d.sources));
        assert_eq!(v["audit"].as_array().unwrap().len(), 80);
        assert_eq!(v["quality"]["sources"], "stale");
    }
    assert!(
        get(&d, "settings", &[])["settings"]
            .get("catalog")
            .is_none()
    );
    assert_eq!(get(&d, "pricing", &[])["count"], 1);
}

#[test]
fn tariff_threshold_alias_missing_and_zero() {
    let mut d = base();
    d.rows[0] = change(
        &d.rows[0],
        json!({"calls":1,"uncached":300000,"output":10,"read":0,"total":300010}),
    );
    let v = get(&d, "summary", &[]);
    assert_eq!(v["summary"]["api"], "1.20015");
    assert_eq!(v["summary"]["tariffs"][0], "synthetic:primary:high");
    d.rows[0]["model"] = json!("gen-two-extended");
    d.rows[0]["provider"] = json!("vendor-a");
    assert!(get(&d, "summary", &[])["summary"]["api"].is_null());
    d.config["catalog"] = json!([{"provider":"vendor-a","model":"gen-two-extended","status":"catalog","rates":["0","0",null,null]}]);
    assert_eq!(get(&d, "summary", &[])["summary"]["api"], "0");
    d.rows[0]["read"] = json!(1);
    assert!(get(&d, "summary", &[])["summary"]["api"].is_null());
    d.rows[0] = change(&d.rows[0], json!({"legacy":true,"calls":0,"tools":null}));
    let v = get(&d, "summary", &[]);
    assert!(v["summary"]["calls"].is_null());
    assert!(v["summary"]["tools"].is_null());
}

#[test]
fn period_boundaries_and_card_limits() {
    let mut d = base();
    for (period, days) in [
        ("today", 1),
        ("yesterday", 1),
        ("24h", 1),
        ("7d", 7),
        ("30d", 30),
        ("90d", 90),
        ("month", 29),
        ("previous", 30),
    ] {
        let v = get(&d, "usage", &[("period", period)]);
        assert_eq!(v["days"], days, "{period}");
    }
    for (start, end) in [
        ("2026-02-29", "2026-03-01"),
        ("2026-05-22", "2026-05-01"),
        ("1900-01-01", "2026-01-01"),
    ] {
        assert!(
            build(
                &d,
                "summary",
                &params(&[("period", "custom"), ("from", start), ("to", end)]),
                NOW
            )
            .is_err()
        );
    }
    d.rows[0]["start"] = json!(1700000000);
    for i in 0..6 {
        d.rows.push(change(
            &d.rows[0],
            json!({"sid":i.to_string(),"provider":i.to_string(),"model":i.to_string()}),
        ));
    }
    let v = get(&d, "codexbar", &[]);
    assert_eq!(v["daily"].as_array().unwrap().len(), 120);
    assert_eq!(v["models"].as_array().unwrap().len(), 4);
    assert_eq!(v["providers"].as_array().unwrap().len(), 4);
}

#[test]
fn route_priority_and_partial_money() {
    let mut d = base();
    d.config["prices"] = json!([
 {"provider":"subscription-a","model":"alias","aliases":["gen-one"],"start":"2026-01-01","route":"private-route","rates":["1.000000000001","0","0","0"],"version":"route"},
 {"provider":"subscription-a","model":"gen-one","start":"2026-05-01","rates":["3","0","0","0"],"version":"generic"}]);
    d.rows.push(change(
        &d.rows[0],
        json!({"sid":"other","route":"alternate","actual":"0","timing":"exact"}),
    ));
    d.rows.push(change(
        &d.rows[0],
        json!({"sid":"unpriced","model":"future"}),
    ));
    let v = get(&d, "summary", &[]);
    assert_eq!(v["summary"]["api"], "4.000000000001");
    assert_eq!(v["summary"]["actual"], "0");
    assert_eq!(v["summary"]["tariffs"], json!(["generic", "route"]));
    assert_eq!(v["quality"]["actual"], "partial");
    assert_eq!(v["quality"]["api"], "partial");
    assert_eq!(get(&d, "models", &[])["count"], 3);
}
#[test]
fn no_builtin_price_or_model_without_a_source() {
    let mut d = base();
    d.config["catalog"] = json!([]);
    d.config["prices"] = json!([]);
    assert_eq!(get(&d, "pricing", &[])["count"], 0);
    let result = get(&d, "summary", &[]);
    assert_eq!(result["summary"]["total"], 4400000);
    assert!(result["summary"]["api"].is_null());
}
#[test]
fn independent_tariffs_and_ambiguous_prices() {
    let mut d = base();
    let raw = change(
        &d.rows[0],
        json!({"provider":"new-service","model":"next/name","calls":1,"read":0,"output":0,"total":1000000}),
    );
    d.rows = vec![
        raw.clone(),
        change(&raw, json!({"sid":"other","provider":"broker"})),
    ];
    let first = json!({"provider":"new-service","model":"next/name","start":"2026-01-01","rates":["1.005",null,null,null],"status":"catalog"});
    let second = change(
        &first,
        json!({"provider":"broker","rates":["10",null,null,null]}),
    );
    d.config["catalog"] = json!([first, second]);
    assert_eq!(get(&d, "summary", &[])["summary"]["api"], "11.005");
    d.config["catalog"] = json!([
        first,
        second,
        change(&first, json!({"rates":["3",null,null,null]}))
    ]);
    let out = get(&d, "overview", &[]);
    assert_eq!(out["summary"]["api"], "10");
    assert_eq!(out["summary"]["priced"], 1000000);
    d.config["prices"] = json!([change(
        &first,
        json!({"status":"manual","rates":["9","0","0","0"]})
    )]);
    assert_eq!(get(&d, "summary", &[])["summary"]["api"], "19");
}
#[test]
fn unknown_components_and_empty_known_row_never_create_free_usage() {
    let mut d = base();
    let x = change(
        &d.rows[0],
        json!({"uncached":0,"output":0,"read":0,"total":0,"reasoning":0,"calls":0}),
    );
    let y = change(
        &x,
        json!({"model":"unmapped","sid":"y","output":500,"total":500,"calls":1}),
    );
    d.rows = vec![x.clone(), y];
    let r = get(&d, "summary", &[]);
    assert!(r["summary"]["api"].is_null());
    d.rows[0] = change(&x, json!({"uncached":1000000,"total":1000000,"calls":2}));
    let r = get(&d, "summary", &[]);
    assert!(r["summary"]["api_output"].is_null());
    assert_eq!(r["summary"]["api_uncached"], "2");
    d.config["prices"] = json!([{"model":"unmapped","provider":"subscription-a","start":"2025-01-01","rates":[null,"0",null,null]}]);
    assert_eq!(get(&d, "summary", &[])["summary"]["api_output"], "0");
}
#[test]
fn reasoning_conflict_is_independent_of_feed_order() {
    let mut d = base();
    let p = d.config["catalog"][0].clone();
    let q = change(&p, json!({"separate_reasoning":true}));
    for arr in [json!([p, q]), json!([q, p])] {
        d.config["catalog"] = arr;
        assert!(get(&d, "summary", &[])["summary"]["api"].is_null());
    }
}
#[test]
fn duplicate_name_routes_remain_distinguishable_in_card() {
    let mut d = base();
    d.rows.push(change(
        &d.rows[0],
        json!({"sid":"other","route":"alternate"}),
    ));
    let v = get(&d, "codexbar", &[]);
    assert_ne!(v["models"][0]["name"], v["models"][1]["name"]);
    assert!(!v.to_string().contains("private-route"));
}
#[test]
fn page_revision_matches_entire_ordered_dataset() {
    let mut d = base();
    d.rows.push(change(
        &d.rows[0],
        json!({"sid":"s:2","model":"another","total":1}),
    ));
    let a = get(&d, "models", &[("limit", "1")]);
    let b = get(&d, "models", &[("limit", "1"), ("offset", "1")]);
    assert!(a["snapshot"].is_string());
    assert_eq!(a["snapshot"], b["snapshot"]);
    d.rows[1]["total"] = json!(5000000);
    let c = get(&d, "models", &[("limit", "1"), ("offset", "1")]);
    assert_ne!(a["snapshot"], c["snapshot"]);
}
