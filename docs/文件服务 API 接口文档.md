# 文件服务 API 接口文档

供前端开发接入使用的接口说明。服务默认监听 `http://0.0.0.0:8047`，无身份验证。

---

## 1. 基础说明

| 项目 | 说明 |
|------|------|
| **Base URL** | `http://<host>:8047`（示例：`http://localhost:8047`） |
| **请求体限制** | 单次请求体大小上限，默认 **100MB**（可通过环境变量 `FILESERVER_MAX_BODY_SIZE` 配置，例如 `200MB` / `1GiB` / `104857600`） |
| **Content-Type** | 上传接口使用 `multipart/form-data`，其余见各接口说明 |
| **错误响应** | 非 2xx 时多为纯文本错误信息，无统一 JSON 结构 |

---

## 2. 同步批量上传

**接口**：`POST /api/files/upload/sync`  
**Content-Type**：`multipart/form-data`

### 请求体（multipart 字段）

| 字段名 | 类型 | 必填 | 说明 |
|--------|------|------|------|
| `file` | File | 是（可多个） | 文件二进制，可重复多次实现批量上传 |
| `business` | string | 否 | 业务标识，与 `file` 按顺序一一对应；若少于 file 数量则未指定的使用最后一个 business 或默认 `unknow` |

- **配对规则**：第 1 个 `file` 对应第 1 个 `business`，第 2 个 `file` 对应第 2 个 `business`，以此类推；缺少的 business 用最后一个或默认值。

### 响应：200 OK

```json
{
  "success": [
    {
      "file_id": "550e8400-e29b-41d4-a716-446655440000",
      "original_name": "example.pdf",
      "size": 1024,
      "storage_path": "uploads/2025/03/18/550e8400-e29b-41d4-a716-446655440000_example.pdf",
      "business": "order"
    }
  ],
  "failed": [
    {
      "field_name": "large.zip",
      "message": "No space left on device"
    }
  ]
}
```

| 字段 | 类型 | 说明 |
|------|------|------|
| `success` | array | 上传成功的文件列表 |
| `success[].file_id` | string | 文件唯一 ID（UUID），后续下载/预览/删除用 |
| `success[].original_name` | string | 原始文件名 |
| `success[].size` | number | 文件大小（字节） |
| `success[].storage_path` | string | 服务端存储相对路径（仅供参考） |
| `success[].business` | string | 业务标识 |
| `failed` | array | 失败项 |
| `failed[].field_name` | string \| null | 对应文件名（可能为空） |
| `failed[].message` | string | 错误信息 |

### 错误

- **400 Bad Request**：multipart 解析失败等，响应体为错误说明文本。

---

## 3. 异步批量上传

**接口**：`POST /api/files/upload/async`  
**Content-Type**：`multipart/form-data`

请求体字段与「同步批量上传」相同：`file`（可多个）、`business`（可选，与 file 按顺序配对）。

### 响应：200 OK

```json
{
  "task_id": "7c9e6679-7425-40de-944b-e07fc1f90ae7",
  "total_files": 5
}
```

| 字段 | 类型 | 说明 |
|------|------|------|
| `task_id` | string | 异步任务 ID，用于查询进度 |
| `total_files` | number | 本批次文件总数 |

### 错误

- **400 Bad Request**：未包含任何 `file` 或解析失败，响应体为错误说明文本。

### 前端建议

1. 调用本接口后保存 `task_id`。
2. 轮询「查询异步上传进度」接口，根据 `finished` 判断是否结束，用 `completed_file_ids` 得到已成功的文件 ID 列表。

---

## 4. 查询异步上传进度

**接口**：`GET /api/files/upload/async/:task_id/progress`

### 路径参数

| 参数 | 类型 | 说明 |
|------|------|------|
| `task_id` | string | 异步上传返回的 `task_id` |

### 响应：200 OK

```json
{
  "task_id": "7c9e6679-7425-40de-944b-e07fc1f90ae7",
  "total": 5,
  "completed": 3,
  "failed": 0,
  "finished": false,
  "completed_file_ids": [
    "id-1",
    "id-2",
    "id-3"
  ],
  "errors": []
}
```

| 字段 | 类型 | 说明 |
|------|------|------|
| `task_id` | string | 任务 ID |
| `total` | number | 总文件数 |
| `completed` | number | 已成功完成数 |
| `failed` | number | 失败数 |
| `finished` | boolean | 是否已全部结束（成功+失败=total） |
| `completed_file_ids` | string[] | 已完成的文件 ID 列表，用于业务关联 |
| `errors` | array | 失败项列表 |
| `errors[].field_name` | string \| null | 失败对应的文件名 |
| `errors[].message` | string | 错误信息 |

### 错误

- **404 Not Found**：`task_id` 不存在，响应体为 `task_id not found: <task_id>`。

---

## 5. 获取文件列表（分页）

**接口**：`GET /api/files`

获取已上传文件的元数据列表，支持：

- 不传 `business`：返回**所有业务**下的文件
- 传 `business`：仅返回该业务下的文件
- 分页：默认每页 **100** 条

### Query 参数

| 参数 | 类型 | 必填 | 说明 |
|------|------|------|------|
| `business` | string | 否 | 业务标识；不传/空表示查询所有业务 |
| `page` | number | 否 | 页码，从 1 开始，默认 1 |
| `page_size` | number | 否 | 每页条数，默认 100，最大 1000 |
| `pageSize` | number | 否 | `page_size` 的别名（兼容驼峰参数） |

### 响应：200 OK

按 `created_at` 倒序返回。

```json
{
  "page": 1,
  "pageSize": 100,
  "total": 2,
  "items": [
    {
      "id": "550e8400-e29b-41d4-a716-446655440000",
      "storage_path": "uploads/xxxx_xxxx_example.pdf",
      "original_name": "example.pdf",
      "size": 1024,
      "business": "order",
      "mime_type": "application/pdf",
      "created_at": 1742233445566
    }
  ]
}
```

| 字段 | 类型 | 说明 |
|------|------|------|
| `page` | number | 当前页（从 1 开始） |
| `pageSize` | number | 每页条数 |
| `total` | number | 符合条件的总条数 |
| `items` | array | 本页文件元数据列表 |
| `items[].id` | string | 文件 ID（上传时生成） |
| `items[].storage_path` | string | 存储相对路径（仅供参考） |
| `items[].original_name` | string | 原始文件名 |
| `items[].size` | number | 文件大小（字节） |
| `items[].business` | string | 业务标识 |
| `items[].mime_type` | string | MIME 类型 |
| `items[].created_at` | number | 创建时间（Unix 毫秒） |

### 前端示例

```javascript
// 全量：默认 page=1&page_size=100
const all = await fetch('/api/files').then(r => r.json());

// 按业务过滤 + 分页
const orderPage2 = await fetch('/api/files?business=order&page=2&page_size=50').then(r => r.json());
```

---

## 6. 文件下载

**接口**：`GET /api/files/:file_id/download`

以附件形式下载文件（浏览器会弹出保存或另存为）。

### 路径参数

| 参数 | 类型 | 说明 |
|------|------|------|
| `file_id` | string | 文件 ID（上传成功后返回的 `file_id`） |

### 响应：200 OK

- **Content-Type**：`application/octet-stream`
- **Content-Disposition**：`attachment; filename="原始文件名"`
- **Body**：文件二进制流

文件名中的非 ASCII 和控制字符会被替换为 `_`。

### 错误

- **404 Not Found**：文件 ID 不存在或磁盘文件缺失，响应体为错误说明文本。
- **500 Internal Server Error**：读文件失败，响应体为错误说明文本。

### 前端示例

```javascript
// 新窗口/标签页下载
window.open(`/api/files/${fileId}/download`);

// 或 fetch + 创建 Blob 下载
const res = await fetch(`/api/files/${fileId}/download`);
const blob = await res.blob();
const url = URL.createObjectURL(blob);
const a = document.createElement('a');
a.href = url;
a.download = res.headers.get('Content-Disposition')?.split('filename="')[1]?.split('"')[0] || 'download';
a.click();
URL.revokeObjectURL(url);
```

---

## 6. 文件预览

**接口**：`GET /api/files/:file_id/preview`

在浏览器内联展示（如图片、PDF），使用文件元数据中的 MIME 类型。

### 路径参数

| 参数 | 类型 | 说明 |
|------|------|------|
| `file_id` | string | 文件 ID |

### 响应：200 OK

- **Content-Type**：根据文件类型（如 `image/png`、`application/pdf`），未识别时为 `application/octet-stream`
- **Content-Disposition**：`inline; filename="原始文件名"`
- **Body**：文件二进制流

### 错误

与「文件下载」相同（404/500，文本错误体）。

### 前端示例

```html
<!-- 图片 -->
<img src="/api/files/550e8400-e29b-41d4-a716-446655440000/preview" alt="预览" />

<!-- PDF（部分浏览器支持内联） -->
<iframe src="/api/files/550e8400-e29b-41d4-a716-446655440000/preview" />
```

---

## 8. 文件删除

**接口**：`DELETE /api/files/:file_id`

删除文件元数据并删除磁盘文件。

### 路径参数

| 参数 | 类型 | 说明 |
|------|------|------|
| `file_id` | string | 文件 ID |

### 响应：204 No Content

无响应体，表示删除成功。

### 错误

- **404 Not Found**：文件 ID 不存在，响应体为 `file not found: <file_id>`。
- **500 Internal Server Error**：删除元数据失败，响应体为错误说明文本。

---

## 9. 接口一览

| 方法 | 路径 | 说明 |
|------|------|------|
| POST | `/api/files/upload/sync` | 同步批量上传 |
| POST | `/api/files/upload/async` | 异步批量上传 |
| GET | `/api/files/upload/async/:task_id/progress` | 查询异步上传进度 |
| GET | `/api/files` | 获取文件列表（支持 business/全量，分页） |
| GET | `/api/files/:file_id/download` | 文件下载（attachment） |
| GET | `/api/files/:file_id/preview` | 文件预览（inline） |
| DELETE | `/api/files/:file_id` | 文件删除 |

---

## 10. 附录：业务标识 business

- 用于区分不同业务模块的文件，便于按业务维度管理或扩展。
- 上传时可传多个 `business`，与多个 `file` 按顺序一一对应；少传的会使用最后一个或默认值 `unknow`。
- 合法字符外的 `/ \ : * ? " < > | .` 及控制字符会被替换为 `_`，且会截断到 128 字符。

---

*文档版本与当前服务实现一致，如有变更以实际代码为准。*
