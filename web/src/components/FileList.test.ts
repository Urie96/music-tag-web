// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'

import FileList from './FileList.vue'

/** 只测表头：排序按钮与状态筛选都在表头里（列表体用虚拟滚动，不给数据就行） */
function mountList(props: Record<string, unknown> = {}) {
  return mount(FileList, {
    props: {
      entries: [],
      active: null,
      selectedPaths: [],
      sort: 'name',
      order: 'asc',
      stateFilter: '',
      ...props,
    },
  })
}

const headerButton = (w: ReturnType<typeof mountList>, label: string) =>
  w.findAll('button').find((b) => b.text().startsWith(label))!

describe('FileList 表头', () => {
  it('点当前排序列：切换升降序', async () => {
    const w = mountList({ sort: 'name', order: 'asc' })
    await headerButton(w, '名称').trigger('click')
    expect(w.emitted('sort-change')![0]).toEqual([{ sort: 'name', order: 'desc' }])
  })

  it('点另一列：换成该列并从升序开始', async () => {
    const w = mountList({ sort: 'name', order: 'desc' })
    await headerButton(w, '大小').trigger('click')
    expect(w.emitted('sort-change')![0]).toEqual([{ sort: 'size', order: 'asc' }])

    await headerButton(w, '修改时间').trigger('click')
    expect(w.emitted('sort-change')![1]).toEqual([{ sort: 'mtime', order: 'asc' }])
  })

  it('当前列的箭头方向跟着 order 走', () => {
    expect(mountList({ sort: 'size', order: 'desc' }).find('button.ml-auto').text()).toBe('大小↓')
    expect(mountList({ sort: 'size', order: 'asc' }).find('button.ml-auto').text()).toBe('大小↑')
    expect(mountList({ sort: 'name', order: 'asc' }).find('button.ml-auto').text()).toBe('大小')
  })

  it('状态列里的下拉改了就发 update:stateFilter', async () => {
    const w = mountList()
    const select = w.find('select')
    expect(select.element.value).toBe('')
    await select.setValue('none')
    expect(w.emitted('update:stateFilter')![0]).toEqual(['none'])
  })
})

describe('平铺模式的相对目录', () => {
  it('relativeDir 只留目录部分，根上的文件返回空串', async () => {
    const { relativeDir } = await import('@/lib/format')
    expect(relativeDir('/A/2020/1.flac', '/A')).toBe('2020')
    expect(relativeDir('/A/2020/1.flac', '/')).toBe('A/2020')
    expect(relativeDir('/A/1.flac', '/A')).toBe('')
    expect(relativeDir('/A/B/C/D/1.flac', '/A/B')).toBe('C/D')
  })
})
