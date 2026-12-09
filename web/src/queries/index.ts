import { computed, toValue, type MaybeRefOrGetter } from 'vue'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'

import {
  cancelJob,
  deleteFiles,
  getJob,
  getMeta,
  getTags,
  listDir,
  listJobs,
  listRecords,
  putTags,
  putTagsBatch,
  reconcileRecords,
  startAutotagJob,
  tidy,
  type BatchAsyncMode,
  type ListQuery,
} from '@/api/endpoints'
import type {
  AutotagJobRequest,
  BatchWriteRequest,
  Job,
  JobItemState,
  JobKind,
  JobState,
  RecordState,
  TagsWriteRequest,
  TagsWriteResult,
  TidyRequest,
} from '@/api/types'

/** /meta 拉一次即可：能力表/限制都在里面（docs/api.md §3.1） */
export function useMeta() {
  return useQuery({
    queryKey: ['meta'],
    queryFn: getMeta,
    staleTime: 5 * 60_000,
    retry: 1,
  })
}

export function useDirList(
  query: MaybeRefOrGetter<ListQuery>,
  enabled: MaybeRefOrGetter<boolean> = true,
) {
  return useQuery({
    queryKey: computed(() => ['fs', toValue(query)] as const),
    queryFn: () => listDir(toValue(query)),
    enabled: computed(() => toValue(enabled)),
    placeholderData: keepPreviousData,
    staleTime: 5_000,
    retry: 0,
  })
}

/** 单个文件的标签（§3.3）。切文件时不保留旧数据，避免编辑到上一个文件。 */
export function useTags(path: MaybeRefOrGetter<string | null>) {
  return useQuery({
    queryKey: computed(() => ['tags', toValue(path)] as const),
    queryFn: () => getTags(toValue(path) as string),
    enabled: computed(() => Boolean(toValue(path))),
    staleTime: 0,
    retry: 0,
  })
}

/** 写标签（§3.4）。成功后失效 tags 与目录列表（大小/时间/角标可能变）。 */
export function useWriteTags() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (body: TagsWriteRequest) => putTags(body),
    onSuccess: (result: TagsWriteResult, body) => {
      void qc.invalidateQueries({ queryKey: ['tags', body.path] })
      if (result.renamed_to) void qc.invalidateQueries({ queryKey: ['tags', result.renamed_to] })
      void qc.invalidateQueries({ queryKey: ['records'] })
      void qc.invalidateQueries({ queryKey: ['fs'] })
    },
  })
}

/* ---------------- 批量（§3.5） ---------------- */

export function useBatchWrite() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (vars: { body: BatchWriteRequest; async: BatchAsyncMode }) =>
      putTagsBatch(vars.body, vars.async),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['fs'] })
      void qc.invalidateQueries({ queryKey: ['records'] })
    },
  })
}

/* ---------------- 作业（§3.12–§3.16） ---------------- */

export function useJobs(
  query: MaybeRefOrGetter<{
    kind?: JobKind
    state?: JobState
    page?: number
    page_size?: number
  }>,
) {
  return useQuery({
    queryKey: computed(() => ['jobs', toValue(query)] as const),
    queryFn: () => listJobs(toValue(query)),
    placeholderData: keepPreviousData,
  })
}

export function useJob(
  id: MaybeRefOrGetter<string | null>,
  items: MaybeRefOrGetter<{ items_page?: number; items_page_size?: number; items_state?: JobItemState }> = {},
) {
  return useQuery({
    queryKey: computed(() => ['job', toValue(id), toValue(items)] as const),
    queryFn: () => getJob(toValue(id) as string, toValue(items)),
    enabled: computed(() => Boolean(toValue(id))),
    placeholderData: keepPreviousData,
  })
}

export function useStartAutotagJob() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (body: AutotagJobRequest) => startAutotagJob(body),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['jobs'] })
    },
  })
}

export function useCancelJob() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => cancelJob(id),
    onSuccess: (job: Job) => {
      void qc.invalidateQueries({ queryKey: ['job', job.id] })
      void qc.invalidateQueries({ queryKey: ['jobs'] })
    },
  })
}

/* ---------------- 记录（§3.17） ---------------- */

export function useRecords(
  query: MaybeRefOrGetter<{
    prefix?: string
    state?: RecordState
    page?: number
    page_size?: number
  }>,
) {
  return useQuery({
    queryKey: computed(() => ['records', toValue(query)] as const),
    queryFn: () => listRecords(toValue(query)),
    placeholderData: keepPreviousData,
  })
}

/* ---------------- 删文件（§3.21） ---------------- */

export function useDeleteFiles() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (paths: string[]) => deleteFiles(paths),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['fs'] })
      void qc.invalidateQueries({ queryKey: ['records'] })
    },
  })
}

/* ---------------- 记录认领（§3.20） ---------------- */

/** 文件被 mv 走后，把历史记录按文件身份认领回新路径（D33）。 */
export function useReconcileRecords() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (body: { paths?: string[]; recursive?: boolean; dry_run?: boolean }) =>
      reconcileRecords(body),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['records'] })
      void qc.invalidateQueries({ queryKey: ['fs'] })
    },
  })
}

/* ---------------- 整理（§3.18） ---------------- */

export function useTidy() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (body: TidyRequest) => tidy(body),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ['fs'] })
      void qc.invalidateQueries({ queryKey: ['records'] })
    },
  })
}
