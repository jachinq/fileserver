//! 文件存储与元数据管理

use crate::model::{AsyncUploadError, AsyncUploadProgress, FileMeta};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

const META_FILE_PREFIX: &str = "file_meta_";
const META_FILE_SUFFIX: &str = ".json";
/// 业务未指定时使用的元数据文件名
pub const DEFAULT_BUSINESS: &str = "unknow";
const UPLOAD_DIR: &str = "uploads";

#[derive(Default, Serialize, Deserialize)]
struct MetaStoreData {
    files: HashMap<String, FileMeta>,
}

/// 应用状态：元数据存储 + 异步任务进度
pub struct AppState {
    /// 数据目录（存放 file_meta_xxx.json 和 uploads/）
    pub data_dir: PathBuf,
    /// 文件 ID -> 元数据（全局查找）
    meta_by_id: Arc<RwLock<HashMap<String, FileMeta>>>,
    /// 业务 -> 该业务下的元数据（按业务持久化）
    meta_by_business: Arc<RwLock<HashMap<String, MetaStoreData>>>,
    /// 异步上传 task_id -> 进度
    async_progress: Arc<RwLock<HashMap<String, AsyncUploadProgress>>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir: data_dir.clone(),
            meta_by_id: Arc::new(RwLock::new(HashMap::new())),
            meta_by_business: Arc::new(RwLock::new(HashMap::new())),
            async_progress: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 业务名规范化为安全文件名片段，空或非法则返回 DEFAULT_BUSINESS
    fn normalize_business(s: &str) -> String {
        let s = s.trim();
        let safe: String = s
            .chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '.' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .take(128)
            .collect::<String>()
            .trim()
            .to_string();
        if safe.is_empty() {
            DEFAULT_BUSINESS.to_string()
        } else {
            safe
        }
    }

    /// 某业务对应的元数据文件路径，如 file_meta_unknow.json
    fn meta_file_path(&self, business: &str) -> PathBuf {
        let key = Self::normalize_business(business);
        let name = format!("{}{}{}", META_FILE_PREFIX, key, META_FILE_SUFFIX);
        self.data_dir.join(name)
    }

    /// 从磁盘加载元数据：扫描 file_meta_*.json，按业务加载并合并到内存
    pub async fn load_meta(&self) -> std::io::Result<()> {
        let prefix = META_FILE_PREFIX;
        let suffix = META_FILE_SUFFIX;
        let mut entries = tokio::fs::read_dir(&self.data_dir).await?;
        let mut by_business = HashMap::new();
        let mut by_id = HashMap::new();

        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let business = if name == "file_meta.json" {
                // 兼容旧版单文件，视为默认业务
                DEFAULT_BUSINESS.to_string()
            } else if name.starts_with(prefix) && name.ends_with(suffix) {
                name[prefix.len()..name.len() - suffix.len()].to_string()
            } else {
                continue;
            };
            let path = entry.path();
            if let Ok(data) = tokio::fs::read_to_string(&path).await {
                if let Ok(store) = serde_json::from_str::<MetaStoreData>(&data) {
                    for (id, meta) in &store.files {
                        by_id.insert(id.clone(), meta.clone());
                    }
                    by_business.insert(business, store);
                }
            }
        }

        *self.meta_by_id.write().await = by_id;
        *self.meta_by_business.write().await = by_business;
        Ok(())
    }

    /// 仅持久化指定业务的元数据文件
    async fn save_meta_for_business(&self, business: &str) -> std::io::Result<()> {
        let key = Self::normalize_business(business);
        let store = self.meta_by_business.read().await;
        let data = match store.get(&key) {
            Some(d) => d,
            None => return Ok(()),
        };
        let path = self.meta_file_path(business);
        let json = serde_json::to_string_pretty(data).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        if let Some(p) = path.parent() {
            tokio::fs::create_dir_all(p).await?;
        }
        tokio::fs::write(&path, json).await
    }

    /// 生成存储路径：uploads/{uuid}_{safe_filename}
    pub fn storage_path_for(&self, original_name: &str) -> PathBuf {
        let safe = sanitize_filename(original_name);
        let name = format!("{}_{}", Uuid::new_v4(), safe);
        PathBuf::from(UPLOAD_DIR).join(name)
    }

    /// 写入一条元数据并持久化到对应业务的 file_meta_xxx.json
    pub async fn insert_meta(&self, meta: FileMeta) -> std::io::Result<()> {
        let business_key = Self::normalize_business(&meta.business);
        {
            let mut by_id = self.meta_by_id.write().await;
            by_id.insert(meta.id.clone(), meta.clone());
        }
        {
            let mut by_business = self.meta_by_business.write().await;
            by_business
                .entry(business_key.clone())
                .or_default()
                .files
                .insert(meta.id.clone(), meta);
        }
        self.save_meta_for_business(&business_key).await
    }

    /// 根据 ID 获取元数据
    pub async fn get_meta(&self, file_id: &str) -> Option<FileMeta> {
        self.meta_by_id.read().await.get(file_id).cloned()
    }

    /// 按业务（可选）获取文件元数据列表（按 created_at 倒序），支持分页
    pub async fn list_meta_paged(
        &self,
        business: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> (usize, Vec<FileMeta>) {
        let page = page.max(1);
        let page_size = page_size.clamp(1, 1000);

        let mut all: Vec<FileMeta> = if let Some(biz) = business {
            let key = Self::normalize_business(biz);
            let by_business = self.meta_by_business.read().await;
            by_business
                .get(&key)
                .map(|s| s.files.values().cloned().collect())
                .unwrap_or_default()
        } else {
            let by_id = self.meta_by_id.read().await;
            by_id.values().cloned().collect()
        };

        // 新的在前；时间相同用 id 稳定排序
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.id.cmp(&b.id)));

        let total = all.len();
        let start = (page - 1).saturating_mul(page_size);
        if start >= total {
            return (total, Vec::new());
        }
        let end = (start + page_size).min(total);
        (total, all[start..end].to_vec())
    }

    /// 根据 ID 删除元数据，并更新对应业务的元数据文件
    pub async fn remove_meta(&self, file_id: &str) -> std::io::Result<Option<FileMeta>> {
        let removed = self.meta_by_id.write().await.remove(file_id);
        if let Some(ref meta) = removed {
            let business_key = Self::normalize_business(&meta.business);
            if let Some(store) = self.meta_by_business.write().await.get_mut(&business_key) {
                store.files.remove(file_id);
            }
            self.save_meta_for_business(&business_key).await?;
        }
        Ok(removed)
    }

    /// 获取文件在磁盘上的绝对路径
    pub fn absolute_path(&self, storage_path: &str) -> PathBuf {
        self.data_dir.join(storage_path)
    }

    /// 注册异步任务进度
    pub async fn register_async_task(&self, task_id: String, total: usize) {
        let mut map = self.async_progress.write().await;
        map.insert(
            task_id.clone(),
            AsyncUploadProgress {
                task_id,
                total,
                completed: 0,
                failed: 0,
                finished: false,
                completed_file_ids: Vec::new(),
                errors: Vec::new(),
            },
        );
    }

    /// 更新异步任务：成功一个
    pub async fn async_task_completed_one(&self, task_id: &str, file_id: String) {
        let mut map = self.async_progress.write().await;
        if let Some(p) = map.get_mut(task_id) {
            p.completed += 1;
            p.completed_file_ids.push(file_id);
            p.finished = p.completed + p.failed >= p.total;
        }
    }

    /// 更新异步任务：失败一个
    pub async fn async_task_failed_one(
        &self,
        task_id: &str,
        field_name: Option<String>,
        message: String,
    ) {
        let mut map = self.async_progress.write().await;
        if let Some(p) = map.get_mut(task_id) {
            p.failed += 1;
            p.errors.push(AsyncUploadError {
                field_name,
                message,
            });
            p.finished = p.completed + p.failed >= p.total;
        }
    }

    /// 查询异步上传进度
    pub async fn get_async_progress(&self, task_id: &str) -> Option<AsyncUploadProgress> {
        self.async_progress.read().await.get(task_id).cloned()
    }
}

fn sanitize_filename(name: &str) -> String {
    let s = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect::<String>();
    if s.is_empty() {
        "unnamed".to_string()
    } else {
        s
    }
}
