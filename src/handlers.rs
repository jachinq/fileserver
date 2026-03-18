//! HTTP 接口：文件同步/异步上传、进度查询、下载、删除

use crate::model::{
    AsyncUploadProgress, AsyncUploadResponse, FileListQuery, FileListResponse, FileMeta,
    SyncUploadError, SyncUploadItem, SyncUploadResponse,
};
use crate::storage::{AppState, DEFAULT_BUSINESS};
use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use std::sync::Arc;
use tracing::info;
use uuid::Uuid;

/// 根据文件名推断 MIME 类型
fn mime_from_filename(name: &str) -> String {
    mime_guess::from_path(name)
        .first_raw()
        .unwrap_or("application/octet-stream")
        .to_string()
}

type SharedState = Arc<AppState>;

/// 解析 multipart：收集所有 file 与 business 字段（按顺序配对）
async fn parse_multipart_batch(
    mut multipart: Multipart,
) -> Result<Vec<(Option<String>, Vec<u8>, String)>, (StatusCode, String)> {
    let mut files: Vec<(Option<String>, Vec<u8>)> = Vec::new();
    let mut businesses: Vec<String> = Vec::new();

    while let Some(field) = multipart.next_field().await.map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            format!("multipart error: {}", e),
        )
    })? {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            let filename = field.file_name().map(String::from);
            let data = field
                .bytes()
                .await
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
                .to_vec();
            files.push((filename, data));
        } else if name == "business" {
            let text = field
                .text()
                .await
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
                .trim()
                .to_string();
            businesses.push(text);
        }
    }

    let mut paired = Vec::with_capacity(files.len());
    for (i, (filename, data)) in files.into_iter().enumerate() {
        let business = businesses
            .get(i)
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| businesses.last().cloned())
            .unwrap_or_else(|| DEFAULT_BUSINESS.to_string());
        paired.push((filename, data, business));
    }
    Ok(paired)
}

/// 同步批量上传
pub async fn upload_sync(
    State(state): State<SharedState>,
    multipart: Multipart,
) -> Result<Json<SyncUploadResponse>, (StatusCode, String)> {
    let batch = parse_multipart_batch(multipart).await?;
    info!(
        "upload_sync: files={}, names={:?}",
        batch.len(),
        batch.iter().map(|(n, _, _)| n.clone().unwrap_or_default()).collect::<Vec<_>>()
    );
    let mut success = Vec::new();
    let mut failed = Vec::new();

    for (idx, (filename, data, business)) in batch.into_iter().enumerate() {
        let original_name = filename.unwrap_or_else(|| format!("file_{}", idx));
        let size = data.len() as u64;

        let file_id = Uuid::new_v4().to_string();
        let storage_path = state.storage_path_for(&original_name);
        let storage_path_str = storage_path.to_string_lossy().to_string();

        let abs_path = state.absolute_path(&storage_path_str);
        if let Some(parent) = abs_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        if let Err(e) = tokio::fs::write(&abs_path, &data).await {
            failed.push(SyncUploadError {
                field_name: Some(original_name.clone()),
                message: e.to_string(),
            });
            continue;
        }

        let mime_type = mime_from_filename(&original_name);
        let meta = FileMeta {
            id: file_id.clone(),
            storage_path: storage_path_str.clone(),
            original_name: original_name.clone(),
            size,
            business: business.clone(),
            mime_type: mime_type.clone(),
            created_at: FileMeta::created_at_ms(),
        };
        state
            .insert_meta(meta)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        success.push(SyncUploadItem {
            file_id,
            original_name,
            size,
            storage_path: storage_path_str,
            business,
        });
    }

    Ok(Json(SyncUploadResponse { success, failed }))
}

/// 异步批量上传：先保存到临时位置或直接写盘，在后台写元数据并更新进度
pub async fn upload_async(
    State(state): State<SharedState>,
    multipart: Multipart,
) -> Result<Json<AsyncUploadResponse>, (StatusCode, String)> {
    let batch = parse_multipart_batch(multipart).await?;
    let total = batch.len();
    if total == 0 {
        return Err((
            StatusCode::BAD_REQUEST,
            "no file field in multipart".to_string(),
        ));
    }
    info!(
        "upload_async: files={}, names={:?}",
        batch.len(),
        batch.iter().map(|(n, _, _)| n.clone().unwrap_or_default()).collect::<Vec<_>>()
    );

    let task_id = Uuid::new_v4().to_string();
    state.register_async_task(task_id.clone(), total).await;

    let state_clone = state.clone();
    let task_id_spawn = task_id.clone();
    tokio::spawn(async move {
        for (idx, (filename, data, business)) in batch.into_iter().enumerate() {
            let original_name = filename.unwrap_or_else(|| format!("file_{}", idx));
            let size = data.len() as u64;
            let file_id = Uuid::new_v4().to_string();
            let storage_path = state_clone.storage_path_for(&original_name);
            let storage_path_str = storage_path.to_string_lossy().to_string();
            let abs_path = state_clone.absolute_path(&storage_path_str);

            if let Some(parent) = abs_path.parent() {
                if let Err(e) = tokio::fs::create_dir_all(parent).await {
                    state_clone
                        .async_task_failed_one(
                            &task_id_spawn,
                            Some(original_name),
                            format!("create_dir_all: {}", e),
                        )
                        .await;
                    continue;
                }
            }
            if let Err(e) = tokio::fs::write(&abs_path, &data).await {
                state_clone
                    .async_task_failed_one(
                        &task_id_spawn,
                        Some(original_name),
                        format!("write file: {}", e),
                    )
                    .await;
                continue;
            }

            let mime_type = mime_from_filename(&original_name);
            let meta = FileMeta {
                id: file_id.clone(),
                storage_path: storage_path_str,
                original_name: original_name.clone(),
                size,
                business,
                mime_type,
                created_at: FileMeta::created_at_ms(),
            };
            if state_clone.insert_meta(meta).await.is_err() {
                state_clone
                    .async_task_failed_one(
                        &task_id_spawn,
                        Some(original_name),
                        "insert_meta failed".to_string(),
                    )
                    .await;
                continue;
            }
            state_clone
                .async_task_completed_one(&task_id_spawn, file_id)
                .await;
        }
    });

    Ok(Json(AsyncUploadResponse {
        task_id,
        total_files: total,
    }))
}

/// 查询异步上传进度
pub async fn get_async_progress(
    State(state): State<SharedState>,
    Path(task_id): Path<String>,
) -> Result<Json<AsyncUploadProgress>, (StatusCode, String)> {
    let progress = state.get_async_progress(&task_id).await;
    match progress {
        Some(p) => Ok(Json(p)),
        None => Err((
            StatusCode::NOT_FOUND,
            format!("task_id not found: {}", task_id),
        )),
    }
}

/// 文件下载
pub async fn download(
    State(state): State<SharedState>,
    Path(file_id): Path<String>,
) -> impl IntoResponse {
    let meta = state.get_meta(&file_id).await;
    let Some(meta) = meta else {
        return (
            StatusCode::NOT_FOUND,
            format!("file not found: {}", file_id),
        )
            .into_response();
    };
    let path = state.absolute_path(&meta.storage_path);
    if !path.exists() {
        return (
            StatusCode::NOT_FOUND,
            "file not found on disk".to_string(),
        )
            .into_response();
    }
    match tokio::fs::read(&path).await {
        Ok(data) => {
            let disposition = format!(
                "attachment; filename=\"{}\"",
                escape_ascii_filename(&meta.original_name)
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(header::CONTENT_DISPOSITION, disposition)
                .header(header::CONTENT_LENGTH, meta.size)
                .body(Body::from(data))
                .unwrap()
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
        )
            .into_response(),
    }
}

fn escape_ascii_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii() && c != '"' && !c.is_control() {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// 文件预览：inline 展示，使用元数据中的 MIME 类型
pub async fn preview(
    State(state): State<SharedState>,
    Path(file_id): Path<String>,
) -> impl IntoResponse {
    let meta = state.get_meta(&file_id).await;
    let Some(meta) = meta else {
        return (
            StatusCode::NOT_FOUND,
            format!("file not found: {}", file_id),
        )
            .into_response();
    };
    let path = state.absolute_path(&meta.storage_path);
    if !path.exists() {
        return (
            StatusCode::NOT_FOUND,
            "file not found on disk".to_string(),
        )
            .into_response();
    }
    match tokio::fs::read(&path).await {
        Ok(data) => {
            let disposition = format!(
                "inline; filename=\"{}\"",
                escape_ascii_filename(&meta.original_name)
            );
            let content_type = if meta.mime_type.is_empty() {
                mime_from_filename(&meta.original_name)
            } else {
                meta.mime_type
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CONTENT_DISPOSITION, disposition)
                .header(header::CONTENT_LENGTH, meta.size)
                .body(Body::from(data))
                .unwrap()
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            e.to_string(),
        )
            .into_response(),
    }
}

/// 文件删除
pub async fn delete_file(
    State(state): State<SharedState>,
    Path(file_id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    let meta = state.get_meta(&file_id).await;
    let Some(meta) = meta else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("file not found: {}", file_id),
        ));
    };
    state
        .remove_meta(&file_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let path = state.absolute_path(&meta.storage_path);
    let _ = tokio::fs::remove_file(&path).await;
    Ok(StatusCode::NO_CONTENT)
}

/// 获取文件列表（支持按业务过滤、支持分页）
///
/// Query:
/// - business: 可选，不传/为空表示全部业务
/// - page: 页码，从 1 开始，默认 1
/// - page_size: 每页条数，默认 100（最大 1000）
pub async fn list_files(
    State(state): State<SharedState>,
    Query(q): Query<FileListQuery>,
) -> Result<Json<FileListResponse>, (StatusCode, String)> {
    let business = q
        .business
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(100);

    let (total, items) = state.list_meta_paged(business, page, page_size).await;
    Ok(Json(FileListResponse {
        page: page.max(1),
        page_size: page_size.clamp(1, 1000),
        total,
        items,
    }))
}
