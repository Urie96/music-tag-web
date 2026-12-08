/**
 * 极薄的 fetch 封装。只做三件事：
 *  1. 拼 `/api/v1` 前缀 + query（路径必须 percent-encode，见 docs/api.md §1.2）
 *  2. 把错误信封（§1.4）转成 ApiError，前端按 `code` 分支，不解析 message
 *  3. 统一 JSON 编解码
 */

export const API_PREFIX = '/api/v1'

export interface ApiErrorBody {
  code: string
  message: string
  path?: string | null
  details?: unknown
}

export class ApiError extends Error {
  readonly status: number
  readonly code: string
  readonly path: string | null
  readonly details: unknown

  constructor(status: number, body: ApiErrorBody) {
    super(body.message)
    this.name = 'ApiError'
    this.status = status
    this.code = body.code
    this.path = body.path ?? null
    this.details = body.details ?? null
  }
}

export type QueryParams = Record<string, string | number | boolean | null | undefined>

export function buildUrl(path: string, params?: QueryParams): string {
  let url = API_PREFIX + path
  if (!params) return url
  const usp = new URLSearchParams()
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === '') continue
    usp.set(key, String(value))
  }
  const qs = usp.toString()
  if (qs) url += '?' + qs
  return url
}

interface RequestOptions extends Omit<RequestInit, 'body'> {
  params?: QueryParams
  /** 会被 JSON.stringify */
  json?: unknown
  /** 直接给 body（multipart 用） */
  body?: BodyInit | null
}

async function parseError(res: Response): Promise<ApiError> {
  let body: ApiErrorBody = {
    code: 'UNKNOWN',
    message: `HTTP ${res.status} ${res.statusText}`,
  }
  try {
    const data = (await res.json()) as { error?: ApiErrorBody }
    if (data?.error?.code) body = data.error
  } catch {
    // 非 JSON（例如前置代理的 502 页面）——保留 HTTP 状态
  }
  return new ApiError(res.status, body)
}

export async function request<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const { params, json, headers, ...rest } = options
  const init: RequestInit = { ...rest }
  const h = new Headers(headers)

  if (json !== undefined) {
    h.set('content-type', 'application/json; charset=utf-8')
    init.body = JSON.stringify(json)
  } else if (rest.body !== undefined) {
    init.body = rest.body
  }
  init.headers = h

  let res: Response
  try {
    res = await fetch(buildUrl(path, params), init)
  } catch (err) {
    throw new ApiError(0, {
      code: 'NETWORK_ERROR',
      message: err instanceof Error ? err.message : '网络请求失败',
    })
  }

  if (!res.ok) throw await parseError(res)
  if (res.status === 204) return undefined as T

  const text = await res.text()
  if (!text) return undefined as T
  try {
    return JSON.parse(text) as T
  } catch {
    throw new ApiError(res.status, {
      code: 'BAD_RESPONSE',
      message: '响应不是合法 JSON',
    })
  }
}

export const api = {
  get: <T>(path: string, params?: QueryParams, init?: RequestInit) =>
    request<T>(path, { ...init, method: 'GET', params }),

  put: <T>(path: string, json: unknown, options?: RequestOptions) =>
    request<T>(path, { ...options, method: 'PUT', json }),

  post: <T>(path: string, json?: unknown, options?: RequestOptions) =>
    request<T>(path, { ...options, method: 'POST', json }),

  del: <T>(path: string, params?: QueryParams) =>
    request<T>(path, { method: 'DELETE', params }),

  /** multipart 上传（POST /covers） */
  upload: <T>(path: string, form: FormData) =>
    request<T>(path, { method: 'POST', body: form }),
}
