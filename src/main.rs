//! 统一文件管理服务：同步/异步上传、进度查询、下载、删除（无需身份验证）

mod handlers;
mod model;
mod storage;

use axum::{
    extract::DefaultBodyLimit,
    http::{HeaderValue, Method},
    response::Html,
    routing::{delete, get, post},
    Router,
};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tracing::info;

const DEFAULT_MAX_BODY_SIZE_BYTES: usize = 100 * 1024 * 1024;

fn cors_layer_from_env() -> CorsLayer {
    let allow_origins = std::env::var("CORS_ALLOW_ORIGINS")
        .ok()
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty());

    let allow_credentials = std::env::var("CORS_ALLOW_CREDENTIALS")
        .ok()
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "y"))
        .unwrap_or(false);

    let base = CorsLayer::new()
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(tower_http::cors::Any);

    match (allow_credentials, allow_origins) {
        // 允许携带 cookie/认证信息时，不能用通配 origin，必须显式列出
        (true, Some(origins)) => {
            let values = origins
                .into_iter()
                .filter_map(|o| o.parse::<HeaderValue>().ok())
                .collect::<Vec<_>>();
            base.allow_origin(AllowOrigin::list(values)).allow_credentials(true)
        }
        // 默认：放开所有 Origin（不允许携带 credentials），用于避免前端跨域报错
        _ => base.allow_origin(tower_http::cors::Any),
    }
}

fn parse_size_to_bytes(s: &str) -> Option<u64> {
    let raw = s.trim();
    if raw.is_empty() {
        return None;
    }

    let raw = raw.replace('_', "").replace(' ', "");
    let lower = raw.to_ascii_lowercase();

    let (num_str, unit) = lower
        .chars()
        .position(|c| !c.is_ascii_digit() && c != '.')
        .map(|idx| (&lower[..idx], lower[idx..].trim()))
        .unwrap_or((lower.as_str(), ""));

    if num_str.is_empty() {
        return None;
    }

    let n: f64 = num_str.parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }

    let factor: f64 = match unit {
        "" | "b" => 1.0,
        "k" | "kb" => 1000.0,
        "m" | "mb" => 1000.0 * 1000.0,
        "g" | "gb" => 1000.0 * 1000.0 * 1000.0,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };

    let bytes = (n * factor).round();
    if bytes > (u64::MAX as f64) {
        return None;
    }
    Some(bytes as u64)
}

fn max_body_size_from_env() -> usize {
    let from_env = std::env::var("FILESERVER_MAX_BODY_SIZE").ok();
    let Some(v) = from_env.as_deref() else {
        return DEFAULT_MAX_BODY_SIZE_BYTES;
    };

    let Some(bytes) = parse_size_to_bytes(v) else {
        return DEFAULT_MAX_BODY_SIZE_BYTES;
    };

    usize::try_from(bytes).unwrap_or(usize::MAX)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env().add_directive("fileserver=info".parse()?),
        )
        .init();

    let data_dir = std::env::var("DATA_DIR").unwrap_or_else(|_| "data".to_string());
    let data_dir = PathBuf::from(data_dir);
    tokio::fs::create_dir_all(&data_dir).await?;

    let state = Arc::new(storage::AppState::new(data_dir.clone()));
    state.load_meta().await?;

    let app = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route("/api/files/upload/sync", post(handlers::upload_sync))
        .route("/api/files/upload/async", post(handlers::upload_async))
        .route(
            "/api/files/upload/async/:task_id/progress",
            get(handlers::get_async_progress),
        )
        .route("/api/files", get(handlers::list_files))
        .route("/api/files/:file_id/download", get(handlers::download))
        .route("/api/files/:file_id/preview", get(handlers::preview))
        .route("/api/files/:file_id", delete(handlers::delete_file))
        .layer(cors_layer_from_env())
        .layer(DefaultBodyLimit::max(max_body_size_from_env()))
        .with_state(state);

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], 8047));
    info!("fileserver listening on http://{}", addr);
    info!("data dir: {}", data_dir.display());
    axum::serve(
        tokio::net::TcpListener::bind(addr).await?,
        app,
    )
    .await?;
    Ok(())
}
