//! Оценка по тарифам и отдельный расчёт полных циклов подписок.
use super::{Row, aggregate, amount, date, list, midnight, money, per, text};
use anyhow::{Context, Result};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) const PARTS: [&str; 4] = ["uncached", "output", "read", "write"];

// Тарифы — данные снимка, а не часть сборки. Источник задаёт ставки и пороги.
pub(super) fn catalog(cfg: &Value) -> Vec<Value> {
    let mut all = list(cfg, "catalog").to_vec();
    for item in &mut all {
        if item.is_object() {
            item["status"] = json!("catalog");
        }
    }
    all.extend(
        list(cfg, "prices")
            .iter()
            .filter(|v| v.is_object())
            .cloned()
            .map(|mut p| {
                p["status"] = json!("manual");
                p
            }),
    );
    all
}

pub(super) struct Quote {
    pub parts: [Decimal; 4],
    pub api: Decimal,
    pub tariff: String,
    pub assumed: bool,
}

type Versions<'a> = Vec<(usize, &'a Value)>;

#[derive(Default)]
pub(super) struct Index<'a>(HashMap<(&'a str, &'a str), Versions<'a>>);

impl<'a> Index<'a> {
    pub fn new(catalog: &'a [Value]) -> Self {
        let mut idx = Index::default();
        for (n, item) in catalog.iter().enumerate() {
            for model in std::iter::once(text(item, "model"))
                .chain(list(item, "aliases").iter().filter_map(Value::as_str))
            {
                idx.0
                    .entry((text(item, "provider"), model))
                    .or_default()
                    .push((n, item));
            }
        }
        idx
    }
    pub fn quote(&self, r: &Row<'_>, when: &str) -> Result<Option<Quote>> {
        let model = r.field("model");
        let Some(candidates) = self.0.get(&(r.field("provider"), model)) else {
            return Ok(None);
        };
        let key = |p: &'a Value| {
            (
                p["status"] == "manual",
                !text(p, "route").is_empty(),
                text(p, "model") == model,
                text(p, "start"),
                p["priority"].as_i64().unwrap_or_default(),
            )
        };
        let mut winner: Option<(usize, &Value)> = None;
        let mut conflict = false;
        for &(i, candidate) in candidates {
            if text(candidate, "start") > when
                || (!text(candidate, "until").is_empty() && when >= text(candidate, "until"))
                || (!text(candidate, "route").is_empty()
                    && text(candidate, "route") != r.field("route"))
            {
                continue;
            }
            if let Some((_, best)) = winner {
                match key(candidate).cmp(&key(best)) {
                    std::cmp::Ordering::Less => continue,
                    std::cmp::Ordering::Equal => {
                        if [
                            "rates",
                            "threshold",
                            "high",
                            "currency",
                            "unavailable",
                            "separate_reasoning",
                            "high_reasoning",
                        ]
                        .iter()
                        .any(|k| candidate[*k] != best[*k])
                        {
                            conflict = true;
                        }
                        continue;
                    }
                    std::cmp::Ordering::Greater => {}
                }
            }
            winner = Some((i, candidate));
            conflict = false;
        }
        let Some((n, p)) = winner else {
            return Ok(None);
        };
        if conflict
            || (p["separate_reasoning"] == true && r.n("reasoning") > 0)
            || p["unavailable"].is_string()
            || p["currency"].as_str().is_some_and(|c| c != "USD")
        {
            return Ok(None);
        }
        let tiers = !list(p, "high").is_empty();
        let high = tiers
            && r.n("calls") == 1
            && r.n("uncached")
                .checked_add(r.n("read"))
                .and_then(|v| v.checked_add(r.n("write")))
                .context("invalid token count")?
                > p["threshold"].as_i64().context("threshold")?;
        if p["high_reasoning"] == true && r.n("reasoning") > 0 && (high || r.n("calls") != 1) {
            return Ok(None);
        }
        let rates = list(p, if high { "high" } else { "rates" });
        if rates.len() != 4 {
            return Ok(None);
        }
        let mut parts = [Decimal::ZERO; 4];
        let mut api = Decimal::ZERO;
        for (i, key) in PARTS.iter().enumerate() {
            let tokens = r.n(key);
            if tokens == 0 {
                continue;
            }
            let Some(rate) = amount(rates.get(i).context("rates")?)? else {
                return Ok(None);
            };
            if rate.is_sign_negative() || tokens < 0 {
                return Ok(None);
            }
            parts[i] = rate
                .checked_mul(Decimal::from_i128_with_scale(tokens.into(), 6))
                .context("cost")?;
            api = api.checked_add(parts[i]).context("cost")?;
        }
        let mut tariff = p["version"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}-{n}", text(p, "status")));
        if high {
            tariff.push_str(":high");
        }
        Ok(Some(Quote {
            parts,
            api,
            tariff,
            assumed: tiers && r.n("calls") != 1,
        }))
    }
}

pub(super) struct Cycle<'a> {
    pub sub: &'a Value,
    pub start: f64,
    pub end: f64,
}

impl<'a> Cycle<'a> {
    pub fn new(sub: &'a Value, tz: Tz) -> Result<Self> {
        let start = midnight(date(text(sub, "start"))?, tz)?;
        let end = midnight(date(text(sub, "next"))?, tz)?;
        anyhow::ensure!(end > start, "cycle");
        Ok(Self { sub, start, end })
    }
    pub fn matches(&self, r: &Row<'_>) -> bool {
        (self.start..self.end).contains(&r.time)
            && ["provider", "mode"]
                .iter()
                .all(|k| text(self.sub, k) == r.field(k))
            && ["profile", "route", "model"]
                .iter()
                .all(|k| text(self.sub, k).is_empty() || text(self.sub, k) == r.field(k))
    }
    pub fn bill(&self, rows: &[Row<'_>], now: f64) -> Result<Value> {
        let sub = self.sub;
        let used: Vec<_> = rows
            .iter()
            .filter(|r| r.subscription == text(sub, "name"))
            .collect();
        let mut x = aggregate(&used)?;
        let fee = amount(&sub["fee"])?
            .context("fee")?
            .checked_add(amount(&sub["extra"])?.unwrap_or_default())
            .context("fee")?;
        let currency = sub["currency"].as_str().unwrap_or("USD");
        let total = x["total"].as_i64().context("total")?;
        let api =
            amount(&x["api"])?.filter(|_| total != 0 && x["priced"] == total && currency == "USD");
        let elapsed = now - self.start;
        let forecast = if elapsed >= 86400.0 && now < self.end {
            let duration = (self.end - self.start).to_string().parse::<Decimal>()?;
            let elapsed = elapsed.to_string().parse::<Decimal>()?;
            api.and_then(|v| v.checked_mul(duration)?.checked_div(elapsed))
        } else {
            None
        };
        x["name"] = sub["name"].clone();
        x["start"] = sub["start"].clone();
        x["next"] = sub["next"].clone();
        x["fee"] = money(Some(fee));
        x["currency"] = json!(currency);
        x["saving"] = money(api.and_then(|v| v.checked_sub(fee)));
        x["factor"] = money(api.and_then(|v| v.checked_div(fee)));
        x["reduction"] = money(api.and_then(|v| {
            Decimal::ONE
                .checked_sub(fee.checked_div(v)?)?
                .checked_mul(Decimal::ONE_HUNDRED)
        }));
        x["effective_million"] = per(fee.checked_mul(Decimal::from(1_000_000)), total);
        x["forecast"] = money(forecast);
        x["break_even"] = json!(api.map(|v| v >= fee));
        x["estimated_time"] = json!(used.iter().any(|r| r.field("timing") != "exact"));
        x["outside"] = json!(sub["outside"].as_bool().unwrap_or(true));
        Ok(x)
    }
}
