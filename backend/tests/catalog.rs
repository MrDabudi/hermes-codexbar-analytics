use hermes_analytics::catalog::{Format, Routing, merge, parse};
use hermes_analytics::report::{Snapshot, build};
use serde_json::{Value, json};
use std::collections::HashMap;

#[test]
fn local_json_requires_a_regular_file_and_private_cache() -> anyhow::Result<()> {
    use hermes_analytics::catalog::Catalog;
    use std::{fs, os::unix::fs::PermissionsExt};
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let routes = dir.join("routes");
    let cache = dir.join("catalog-v2.json");
    let mut bytes = br#"{"feeds":[]}"#.to_vec();
    bytes.resize(65535, b' ');
    fs::write(&routes, &bytes)?;
    Catalog::open(dir, &routes)?;
    bytes.push(b' ');
    fs::write(&routes, bytes)?;
    assert!(Routing::load(&routes).is_err());
    fs::write(&cache, br#"{"feeds":{},"rates":[]}"#)?;
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o600))?;
    Catalog::open(dir, &fixture())?;
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o644))?;
    assert!(Catalog::open(dir, &fixture()).is_err());
    fs::remove_file(&cache)?;
    std::os::unix::fs::symlink("missing", &cache)?;
    assert!(Catalog::open(dir, &fixture()).is_err());
    Ok(())
}
#[test]
fn catalog_validates_each_stored_rate() -> anyhow::Result<()> {
    use hermes_analytics::catalog::Catalog;
    use std::{fs, os::unix::fs::PermissionsExt};
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("catalog-v2.json");
    let mut data = json!({
        "feeds": {},
        "rates": [{"provider":"a","model":"b","rates":["1",2,null,null]}]
    });
    fs::write(&path, data.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let catalog = Catalog::open(tmp.path(), &fixture())?;
    assert_eq!(catalog.rates(), data["rates"].as_array().unwrap());
    for bad in [json!({}), json!(false), json!("-1"), json!("invalid")] {
        data["rates"][0]["rates"][2] = bad;
        fs::write(&path, data.to_string())?;
        assert!(Catalog::open(tmp.path(), &fixture()).is_err());
    }
    Ok(())
}

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog.json")
}
fn rules() -> Routing {
    Routing::load(&fixture()).unwrap()
}
fn usage(provider: &str, model: &str, catalog: &[Value]) -> Value {
    let data = Snapshot {
        config: json!({"timezone":"UTC","period":"all","catalog":catalog}),
        sources: vec![json!({"synced":1780090000})],
        rows: vec![
            json!({"sid":"s","provider":provider,"model":model,"route":"route","start":1780000000,"time":1780000000,"calls":1,"total":1000000,"uncached":1000000}),
        ],
        ..Default::default()
    };
    build(&data, "summary", &HashMap::new(), 1780090000.).unwrap()["summary"].clone()
}
#[test]
fn new_provider_dated_updates_no_rebuild() {
    let routes = rules();
    let feed = |n| json!({"fresh":{"models":{"never-seen":{"cost":{"input":n,"output":10}}}}});
    let v = parse(&routes.feeds[0], &feed(1), "2026-05-01", &routes).unwrap();
    assert_eq!(usage("fresh", "never-seen", &v)["api"], "1");
    let mut all = merge(&[], v.clone()).unwrap();
    assert_eq!(merge(&all, v).unwrap(), all);
    all = merge(
        &all,
        parse(&routes.feeds[0], &feed(2), "2026-05-20", &routes).unwrap(),
    )
    .unwrap();
    assert_eq!(usage("fresh", "never-seen", &all)["api"], "2");
    assert_eq!(all.len(), 2);
    all = merge(
        &all,
        parse(&routes.feeds[0], &feed(3), "2026-06-01", &routes).unwrap(),
    )
    .unwrap();
    assert_eq!(usage("fresh", "never-seen", &all)["api"], "2");
    assert!(usage("other", "never-seen", &all)["api"].is_null());
    assert!(usage("fresh", "never-seen-plus", &all)["api"].is_null());
}
#[test]
fn arbitrary_context_tier_and_route_specific_prices() {
    let routes = rules();
    let public = json!({"vendor-a":{"models":{"beta":{"cost":{"input":2,"output":3,"tiers":[{"tier":{"type":"context","size":98},"input":11,"output":17}]}}}},"vendor-b":{"models":{"beta":{"cost":{"input":4,"output":3}}}},"vendor-c":{"models":{"beta":{"cost":{"input":7,"output":3}}}},"vendor-d":{"models":{"beta":{"cost":{"input":9,"output":3}}}}});
    let mut v = parse(&routes.feeds[0], &public, "2026-05-01", &routes).unwrap();
    let broker = json!({"data":[{"id":"vendor-c/beta","pricing":{"prompt":"0.00000975","completion":"0.000015"}}]});
    v.extend(parse(&routes.feeds[1], &broker, "2026-05-01", &routes).unwrap());
    for (p, m, c) in [
        ("vendor-a", "beta", "11"),
        ("subscription-a", "beta-extended", "11"),
        ("vendor-b", "beta", "4"),
        ("studio-b", "beta", "4"),
        ("vendor-c", "beta", "7"),
        ("vendor-d", "beta", "9"),
        ("market", "vendor-c/beta", "9.75"),
        ("market", "market/vendor-c/beta", "9.75"),
    ] {
        assert_eq!(usage(p, m, &v)["api"], c, "{p}");
    }
    assert!(usage("market", "beta", &v)["api"].is_null());
}
#[test]
fn no_invented_zero_or_flattened_variable_rates() {
    let routes = rules();
    let rows = json!({"data":[{"id":"a/future","pricing":{"prompt":"0.000005","completion":"0.000001","overrides":[{"prompt":"0.000011"}]}},{"id":"a/free","pricing":{"prompt":"0","completion":"0"}}]});
    let list = parse(&routes.feeds[1], &rows, "2026-05-01", &routes).unwrap();
    assert!(usage("market", "a/future", &list)["api"].is_null());
    assert_eq!(usage("market", "a/free", &list)["api"], "0");
    assert!(parse(&routes.feeds[1], &json!({"data":[]}), "2026-05-01", &routes).is_err());
    assert!(
        parse(
            &routes.feeds[0],
            &json!({"bad":{"models":{"negative":{"cost":{"input":-1,"output":0}}}}}),
            "2026-05-01",
            &routes
        )
        .is_err()
    );
}

#[test]
fn partial_refresh_does_not_drop_history_or_retry_healthy_source() {
    use hermes_analytics::catalog::Catalog;
    let temp = tempfile::tempdir().unwrap();
    let mut cache = Catalog::open(temp.path(), &fixture()).unwrap();
    let mut requests = vec![];
    let day = chrono::NaiveDate::from_ymd_opt(2026, 5, 21).unwrap();
    cache
        .update(0, day, 10000, |_, _, _| panic!("opt out"))
        .unwrap();
    cache
        .update(1, day, 10000, |feed, _, routes| {
            requests.push(feed.url().to_owned());
            match feed.format {
                Format::ProviderMap => parse(
                    feed,
                    &json!({"fresh":{"models":{"one":{"cost":{"input":1,"output":2}}}}}),
                    "2026-05-21",
                    routes,
                ),
                Format::ModelList => anyhow::bail!("offline"),
            }
        })
        .unwrap();
    assert_eq!(requests.len(), 2);
    let mut cache = Catalog::open(temp.path(), &fixture()).unwrap();
    assert_eq!(cache.rates().len(), 1);
    cache
        .update(1, day, 10030, |_, _, _| panic!("retry before cooldown"))
        .unwrap();
    cache.update(1,day,13601,|feed,_,routes|{assert!(matches!(feed.format,Format::ModelList));parse(feed,&json!({"data":[{"id":"vendor/one","pricing":{"prompt":"0.000002","completion":"0.000004"}}]}),"2026-05-21",routes)}).unwrap();
    assert_eq!(cache.rates().len(), 2);
    cache
        .update(1, day, 110000, |_, _, _| anyhow::bail!("network outage"))
        .unwrap();
    let cache = Catalog::open(temp.path(), &fixture()).unwrap();
    assert_eq!(cache.rates().len(), 2);
    assert_eq!(usage("fresh", "one", cache.rates())["api"], "1");
    assert_eq!(usage("market", "vendor/one", cache.rates())["api"], "2");
    assert!(
        cache
            .diagnostics()
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["state"] == "stale")
    );
}
#[test]
fn replace_config_without_rebuilding() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rules.json");
    let mut cfg: Value = serde_json::from_str(include_str!("fixtures/catalog.json")).unwrap();
    cfg["feeds"][1]["provider"] = json!("third-party");
    cfg["feeds"][1]["url"] = cfg["feeds"][0]["url"].clone();
    cfg["feeds"].as_array_mut().unwrap().remove(0);
    std::fs::write(&file, cfg.to_string()).unwrap();
    let routes = Routing::load(&file).unwrap();
    let private = json!({"data":[{"id":"brand-new/id","pricing":{"prompt":"1.23e-6","completion":"0.000002"}}]});
    let entries = parse(&routes.feeds[0], &private, "2026-03-01", &routes).unwrap();
    assert_eq!(
        usage("third-party", "brand-new/id", &entries)["api"],
        "1.23"
    );
    assert!(usage("market", "brand-new/id", &entries)["api"].is_null());
    cfg["feeds"][0]["url"] = json!("not-a-public-address");
    std::fs::write(&file, cfg.to_string()).unwrap();
    assert!(Routing::load(&file).is_err());
}
#[test]
fn successful_feed_retires_alias_but_keeps_history() {
    let r = rules();
    let raw = json!({"vendor-a":{"models":{"latest":{"cost":{"input":1,"output":2}}}}});
    let old = parse(&r.feeds[0], &raw, "2026-03-01", &r).unwrap();
    let mut json: Value = serde_json::from_str(include_str!("fixtures/catalog.json")).unwrap();
    json["providers"] = json!({});
    let r: Routing = serde_json::from_value(json).unwrap();
    let next = parse(&r.feeds[0], &raw, "2026-05-01", &r).unwrap();
    let updated = merge(&old, next).unwrap();
    assert!(usage("subscription-a", "latest", &updated)["api"].is_null());
    assert_eq!(usage("vendor-a", "latest", &updated)["api"], "1");
    assert!(updated.iter().any(|p| p["provider"] == "subscription-a"
        && p["start"] == "2026-03-01"
        && p["until"] == "2026-05-01"));
}
#[test]
fn high_reasoning_rates_are_not_flattened() {
    let r = rules();
    let raw = json!({"fresh":{"models":{"next":{"cost":{"input":1,"output":2,"tiers":[{"tier":{"type":"context","size":8},"input":3,"output":4,"reasoning":5}]}}}}});
    let entries = parse(&r.feeds[0], &raw, "2026-03-01", &r).unwrap();
    let data = Snapshot {
        config: json!({"timezone":"UTC","period":"all","catalog":entries}),
        sources: vec![json!({"synced":1780090000})],
        rows: vec![
            json!({"sid":"s","provider":"fresh","model":"next","route":"route","start":1780000000,"time":1780000000,"calls":1,"total":1000100,"uncached":1000000,"output":100,"reasoning":90}),
        ],
        ..Default::default()
    };
    assert!(
        build(&data, "summary", &HashMap::new(), 1780090000.).unwrap()["summary"]["api"].is_null()
    );
}
#[test]
fn full_refresh_compares_source_rows_not_removed_aliases() {
    use hermes_analytics::catalog::Catalog;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("feeds.json");
    let mut cfg: Value = serde_json::from_str(include_str!("fixtures/catalog.json")).unwrap();
    cfg["feeds"].as_array_mut().unwrap().truncate(1);
    cfg["providers"] = json!({"fresh":["a","b","c"]});
    let feed = json!({"fresh":{"models":{"latest":{"cost":{"input":1,"output":2}}}}});
    let load = |feed_cfg: &hermes_analytics::catalog::Feed, day: &str, routes: &Routing| {
        parse(feed_cfg, &feed, day, routes)
    };
    std::fs::write(&file, cfg.to_string()).unwrap();
    let mut cache = Catalog::open(tmp.path(), &file).unwrap();
    cache
        .update(1, "2026-03-01".parse().unwrap(), 10000, load)
        .unwrap();
    assert_eq!(cache.rates().len(), 4);
    drop(cache);
    cfg["providers"] = json!({});
    std::fs::write(&file, cfg.to_string()).unwrap();
    let mut cache = Catalog::open(tmp.path(), &file).unwrap();
    cache
        .update(1, "2026-05-01".parse().unwrap(), 120000, load)
        .unwrap();
    drop(cache);
    let loaded = Catalog::open(tmp.path(), &file).unwrap();
    assert_eq!(loaded.diagnostics()[0]["state"], "ok");
    for alias in ["a", "b", "c"] {
        assert!(usage(alias, "latest", loaded.rates())["api"].is_null());
        assert!(
            loaded
                .rates()
                .iter()
                .any(|e| e["provider"] == alias && e["until"] == "2026-05-01")
        );
    }
    assert_eq!(usage("fresh", "latest", loaded.rates())["api"], "1");
}
