import type { JobItem, JobProgress, JobState } from './types'

export interface JobDonePayload {
  state: JobState
  finished_at: string | null
}

export interface JobEventHandlers {
  onProgress?: (p: JobProgress) => void
  onItem?: (item: JobItem) => void
  onDone?: (payload: JobDonePayload) => void
  onError?: (event: Event) => void
}

/**
 * 订阅作业进度（docs/api.md §3.15）。
 * 断线重连由 EventSource 自己处理；后端会先推一次当前快照。
 * 收到 `done` 后必须主动 close()，否则 EventSource 会自动重连并反复收到快照。
 */
export function subscribeJob(jobId: string, handlers: JobEventHandlers): () => void {
  const es = new EventSource(`/api/v1/jobs/${encodeURIComponent(jobId)}/events`)
  let closed = false

  const read = <T,>(event: Event): T | null => {
    try {
      return JSON.parse((event as MessageEvent).data as string) as T
    } catch {
      return null
    }
  }

  es.addEventListener('progress', (event) => {
    const data = read<JobProgress>(event)
    if (data) handlers.onProgress?.(data)
  })

  es.addEventListener('item', (event) => {
    const data = read<JobItem>(event)
    if (data) handlers.onItem?.(data)
  })

  es.addEventListener('done', (event) => {
    const data = read<JobDonePayload>(event)
    closed = true
    es.close()
    if (data) handlers.onDone?.(data)
  })

  es.addEventListener('error', (event) => {
    if (closed) return
    handlers.onError?.(event)
  })

  return () => {
    closed = true
    es.close()
  }
}
