use crate::{
    engine::Engine,
    server::{Site, router},
};
use clap::Parser;
use std::{io::Write, path::PathBuf};

#[derive(Parser)]
struct Args {
    /// Синхронизировать локальные счётчики, вывести сводку и завершиться без HTTP.
    #[arg(long, conflicts_with_all = ["import_v1", "port", "assets"])]
    report: bool,
    /// Вывести JSON вместо краткого текста.
    #[arg(long, requires = "report")]
    json: bool,
    /// Отчётный период. По умолчанию из настроек.
    #[arg(long, requires = "report", value_parser = ["today", "yesterday", "24h", "7d", "30d", "90d", "month", "previous", "all"])]
    period: Option<String>,
    /// Тариф на дату операции или пересчёт по текущим известным ставкам.
    #[arg(long, requires = "report", value_parser = ["reference", "current"])]
    prices: Option<String>,
    #[arg(long, default_value_t = 0)]
    port: u16,
    #[arg(long)]
    state: PathBuf,
    #[arg(long)]
    root: Vec<PathBuf>,
    /// Copy an offline v1 analytics snapshot to a new state directory, then exit.
    #[arg(long)]
    import_v1: Option<PathBuf>,
    #[arg(long, default_value = "pricing-routes.json")]
    feeds: PathBuf,
    #[arg(long, default_value = "../frontend/dist")]
    assets: PathBuf,
}
#[cfg(target_os = "macos")]
fn confirm(phrase: &str) -> bool {
    let Ok(path) = std::env::current_exe() else {
        return false;
    };
    std::process::Command::new(path.with_file_name("confirm-owner"))
        .arg(phrase)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
#[cfg(not(target_os = "macos"))]
fn confirm(_: &str) -> bool {
    false
}
fn print_report(args: Args) -> anyhow::Result<()> {
    // Только полномочия текущего пользователя ОС. Без ключей HTTP, доверия браузера и фоновой загрузки цен.
    let _lock = Site::lock_state(&args.state)?;
    let mut engine = Engine::open(args.state, args.root, args.feeds)?;
    anyhow::ensure!(
        engine.health()["ready"] == true,
        "Нет доступной истории Hermes. Проверьте --root."
    );
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    if let Some(period) = &args.period {
        query.append_pair("period", period);
    }
    if let Some(prices) = &args.prices {
        query.append_pair("prices", prices);
    }
    let data = engine
        .response("summary", &query.finish())
        .map_err(|_| anyhow::anyhow!("Не удалось сформировать отчёт"))?;
    let mut out = std::io::stdout().lock();
    if args.json {
        serde_json::to_writer(&mut out, &data)?;
        writeln!(out)?;
    } else {
        let s = &data["summary"];
        let text = |v: &serde_json::Value| v.as_str().unwrap_or("—").to_owned();
        writeln!(
            out,
            "Период: {} · {} · обновлено: {}",
            text(&data["period"]),
            text(&data["timezone"]),
            text(&data["updated"])
        )?;
        writeln!(
            out,
            "Токены: {} · вход: {} · выход: {}",
            s["total"], s["input"], s["output"]
        )?;
        let price = s["api"]
            .as_str()
            .map(|value| format!("{value} USD"))
            .unwrap_or_else(|| "нет оценки".to_owned());
        writeln!(
            out,
            "Эквивалент API ({}): {} · оценено {} из {} токенов",
            text(&data["prices"]),
            price,
            s["priced"],
            s["total"]
        )?;
        writeln!(
            out,
            "Источники: {} · время: {} · тарифы: {}",
            text(&data["quality"]["sources"]),
            text(&data["quality"]["time"]),
            text(&data["quality"]["api"])
        )?;
    }
    Ok(())
}

#[tokio::main]
pub async fn run() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.report {
        return print_report(args).map_err(|_| {
            anyhow::anyhow!(
                "Не удалось получить сводку. Проверьте --root, права и занятость --state."
            )
        });
    }
    if let Some(old) = args.import_v1 {
        return crate::migration::copy(&old, &args.state);
    }
    let listener =
        tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, args.port)).await?;
    let address = listener.local_addr()?.to_string();
    let site = Site::open(args.state, args.root, &address, &args.feeds, confirm)?;
    site.background();
    let app = router(site, args.assets);
    println!("http://{address}");
    std::io::stdout().flush()?;
    axum::serve(listener, app).await?;
    Ok(())
}
// Darwin: архив из контейнера линкуется штатным clang с локальным SDK, без Rust на Mac.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub extern "C" fn hermes_analytics_run() -> std::ffi::c_int {
    match run() {
        Ok(()) => 0,
        Err(_) => {
            eprintln!(
                "Не удалось запустить Hermes Analytics. Проверьте --root, права, занятость --state и порт."
            );
            1
        }
    }
}
