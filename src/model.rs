//! 文件元数据与 API 请求/响应模型

use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// 文件列表查询（支持 business 过滤与分页）
#[derive(Debug, Clone, Deserialize)]
pub struct FileListQuery {
    /// 业务标识；为空/不传则表示全部业务
    #[serde(default)]
    pub business: Option<String>,
    /// 页码（从 1 开始）
    #[serde(default)]
    pub page: Option<usize>,
    /// 每页条数（默认 100）
    #[serde(default, alias = "pageSize")]
    pub page_size: Option<usize>,
}

/// 文件列表分页响应
#[derive(Debug, Clone, Serialize)]
pub struct FileListResponse {
    pub page: usize,
    #[serde(rename = "pageSize")]
    pub page_size: usize,
    pub total: usize,
    pub items: Vec<FileMeta>,
}

/// 文件元数据（上传时自动生成）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMeta {
    /// 文件唯一 ID（UUID）
    pub id: String,
    /// 存储相对路径（用于读写磁盘）
    pub storage_path: String,
    /// 原始文件名
    pub original_name: String,
    /// 文件大小（字节）
    pub size: u64,
    /// 上传业务标识（由上传方传入）
    pub business: String,
    /// MIME 类型（用于预览等）
    #[serde(default = "default_mime_type")]
    pub mime_type: String,
    /// 创建时间（Unix 时间戳毫秒）
    pub created_at: u64,
}

fn default_mime_type() -> String {
    "application/octet-stream".to_string()
}

impl FileMeta {
    pub fn created_at_ms() -> u64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// 同步上传：单个文件结果
#[derive(Debug, Serialize)]
pub struct SyncUploadItem {
    pub file_id: String,
    pub original_name: String,
    pub size: u64,
    pub storage_path: String,
    pub business: String,
}

/// 同步上传：批量响应
#[derive(Debug, Serialize)]
pub struct SyncUploadResponse {
    pub success: Vec<SyncUploadItem>,
    pub failed: Vec<SyncUploadError>,
}

#[derive(Debug, Serialize)]
pub struct SyncUploadError {
    pub field_name: Option<String>,
    pub message: String,
}

/// 异步上传：创建任务响应
#[derive(Debug, Serialize)]
pub struct AsyncUploadResponse {
    pub task_id: String,
    pub total_files: usize,
}

/// 异步上传进度
#[derive(Debug, Clone, Serialize)]
pub struct AsyncUploadProgress {
    pub task_id: String,
    /// 总文件数
    pub total: usize,
    /// 已完成数（写入磁盘成功）
    pub completed: usize,
    /// 失败数
    pub failed: usize,
    /// 是否已全部结束（完成或失败）
    pub finished: bool,
    /// 已完成的文件 ID 列表
    pub completed_file_ids: Vec<String>,
    /// 失败项
    pub errors: Vec<AsyncUploadError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AsyncUploadError {
    pub field_name: Option<String>,
    pub message: String,
}
