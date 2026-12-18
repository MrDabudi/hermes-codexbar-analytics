// Эксплуатационная проверка: только публичные адреса, без данных и настроек пользователя.
use hermes_analytics::catalog::{Routing, fetch, merge};
use std::collections::BTreeMap;
#[test]
#[ignore = "Запрашивает общедоступные каталоги по HTTPS"]
fn public_feeds() {
    let day = chrono::Utc::now().date_naive().to_string();
    let mut rates = Vec::new();
    let routes = Routing::load(std::path::Path::new("pricing-routes.json")).unwrap();
    for feed in &routes.feeds {
        let incoming = fetch(feed, &day, &routes).unwrap();
        println!("{:?}: {} entries", feed.format, incoming.len());
        rates = merge(&rates, incoming).unwrap();
    }
    let mut coverage = BTreeMap::new();
    for row in &rates {
        if row.get("unavailable").is_none() {
            *coverage
                .entry(row["provider"].as_str().unwrap())
                .or_insert(0) += 1;
        }
    }
    println!("{} providers with standard text rates", coverage.len());
    let required: Vec<String> =
        serde_json::from_str(include_str!("fixtures/coverage.json")).unwrap();
    assert!(!required.is_empty());
    for key in &required {
        let key = key.as_str();
        println!("{}: {:?}", key, coverage.get(key));
        assert!(coverage.get(key).is_some_and(|n| *n > 0));
    }
}
