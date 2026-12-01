use std::net::SocketAddr;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::{Router, routing::get};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use vela_storage::Storage;

pub struct LocalMediaProxy {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl LocalMediaProxy {
    /// Starts a loopback-only (`127.0.0.1`) HTTP server to expose local blobs to local OneBot adapters (e.g., AstrBot).
    pub async fn start(storage: Storage) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let app = Router::new()
            .route("/media/{hash}", get(serve_blob))
            .with_state(storage);

        let task = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, app).await {
                tracing::warn!("local media proxy stopped: {err}");
            }
        });

        tracing::info!("local loopback media proxy listening on http://{addr}");
        Ok(Self { addr, task })
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn shutdown(self) {
        self.task.abort();
    }
}

impl Drop for LocalMediaProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve_blob(
    State(storage): State<Storage>,
    Path(hash): Path<String>,
) -> impl IntoResponse {
    let meta = storage.get_blob_meta(&hash).ok().flatten();
    match storage.get_blob_bytes(&hash) {
        Ok(bytes) => {
            let mut headers = HeaderMap::new();
            let mime = meta
                .and_then(|m| m.mime)
                .unwrap_or_else(|| "application/octet-stream".to_string());
            if let Ok(hv) = HeaderValue::from_str(&mime) {
                headers.insert(header::CONTENT_TYPE, hv);
            }
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            (StatusCode::OK, headers, bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "blob not found").into_response(),
    }
}
