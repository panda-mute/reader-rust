import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useBookshelfStore } from './bookshelf'
import { checkBookUpdates, getBookshelfWithCacheInfo } from '../api/bookshelf'
import { searchBookMultiSSE } from '../api/search'
import { listBrowserCacheSummary } from '../utils/browserCache'

vi.mock('../api/search', () => ({
  searchBookMultiSSE: vi.fn(),
}))

vi.mock('../api/bookshelf', () => ({
  checkBookUpdates: vi.fn(),
  getBookshelfWithCacheInfo: vi.fn(),
  getBookGroups: vi.fn(),
  deleteBook: vi.fn(),
  deleteBooks: vi.fn(),
  saveBookGroupId: vi.fn(),
  saveBookGroup: vi.fn(),
  deleteBookGroup: vi.fn(),
  saveBooks: vi.fn(),
}))

vi.mock('../utils/browserCache', () => ({
  deleteBrowserBookCache: vi.fn(),
  listBrowserCacheSummary: vi.fn(),
}))

vi.mock('../utils/recentBooks', () => ({
  clearRecentReadBooks: vi.fn(),
  getRecentReadBookKey: vi.fn((book) => `${book.origin || ''}::${book.bookUrl}`),
  loadRecentReadBooks: vi.fn(() => []),
  removeRecentReadBook: vi.fn(),
}))

describe('bookshelf search state', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.mocked(getBookshelfWithCacheInfo).mockResolvedValue([])
    vi.mocked(listBrowserCacheSummary).mockResolvedValue([])
    vi.mocked(searchBookMultiSSE).mockReset()
  })

  it('checks for new chapters before reloading the shelf', async () => {
    const report = { updated: 1, failed: 0, remaining: 0 }
    const calls: string[] = []
    vi.mocked(checkBookUpdates).mockImplementation(async () => { calls.push('check'); return report })
    vi.mocked(getBookshelfWithCacheInfo).mockImplementation(async () => { calls.push('load'); return [] })
    const store = useBookshelfStore()

    await expect(store.refreshBooks()).resolves.toEqual(report)
    expect(calls).toEqual(['check', 'load'])
  })

  it('still reloads the shelf when the update check fails', async () => {
    vi.mocked(checkBookUpdates).mockRejectedValue(new Error('timeout'))
    vi.mocked(getBookshelfWithCacheInfo).mockResolvedValue([
      { name: '书', author: '', origin: 'a', bookUrl: 'b' },
    ])
    const store = useBookshelfStore()

    await expect(store.refreshBooks()).rejects.toThrow('timeout')
    expect(store.books).toHaveLength(1)
    expect(store.refreshing).toBe(false)
  })

  it('starts searches across all sources by default', () => {
    const store = useBookshelfStore()

    store.startSearch('星门')

    expect(store.searchKey).toBe('星门')
    expect(store.searchScope).toBe('all')
    expect(store.searchSourceUrl).toBe('')
    expect(store.searchGroup).toBe('')
  })


  it('does not display browser cache counts for uploaded local txt books', async () => {
    vi.mocked(getBookshelfWithCacheInfo).mockResolvedValue([
      {
        name: '本地书',
        author: '本地导入',
        origin: 'local-txt',
        bookUrl: 'local-txt:abc',
        cachedChapterCount: 12,
      },
      {
        name: '远程书',
        author: '作者',
        origin: 'https://source.example',
        bookUrl: 'https://book.example/1',
      },
    ] as never)
    vi.mocked(listBrowserCacheSummary).mockResolvedValue([
      { bookUrl: 'local-txt:abc', cachedChapterCount: 12, bytes: 100, updatedAt: 1 },
      { bookUrl: 'https://book.example/1', cachedChapterCount: 3, bytes: 200, updatedAt: 2 },
    ])
    const store = useBookshelfStore()

    await store.fetchBooks()

    expect(store.books.find((book) => book.bookUrl === 'local-txt:abc')?.browserCachedChapterCount).toBe(0)
    expect(store.books.find((book) => book.bookUrl === 'https://book.example/1')?.browserCachedChapterCount).toBe(3)
  })

  it('can start a search with the active explore source selected', () => {
    const store = useBookshelfStore()

    store.startSearch('星门', { sourceUrl: 'https://m.cuoceng.com' })

    expect(store.searchKey).toBe('星门')
    expect(store.searchScope).toBe('source')
    expect(store.searchSourceUrl).toBe('https://m.cuoceng.com')
  })

  it('keeps search results and avoids restarting SSE when returning to search results', () => {
    const createMockStream = () => {
      const listeners = new Map<string, Array<(event: MessageEvent) => void>>()
      const stream = {
        onmessage: null as ((event: MessageEvent) => void) | null,
        onerror: null as (() => void) | null,
        close: vi.fn(),
        addEventListener: vi.fn((type: string, cb: (event: MessageEvent) => void) => {
          const list = listeners.get(type) || []
          list.push(cb)
          listeners.set(type, list)
        }),
        emit(type: string, data: unknown) {
          const event = { data: JSON.stringify(data) } as MessageEvent
          if (type === 'message') {
            stream.onmessage?.(event)
            return
          }
          for (const cb of listeners.get(type) || []) cb(event)
        },
      }
      return stream
    }

    const firstStream = createMockStream()
    const secondStream = createMockStream()
    vi.mocked(searchBookMultiSSE)
      .mockReturnValueOnce(firstStream as unknown as EventSource)
      .mockReturnValueOnce(secondStream as unknown as EventSource)

    const store = useBookshelfStore()
    store.startSearch('星门')

    // Initial mount executes SSE search
    expect(store.executeSearch()).toBe(true)
    expect(searchBookMultiSSE).toHaveBeenCalledTimes(1)
    firstStream.emit('message', {
      searchedCount: 2,
      totalSources: 10,
      data: [{ name: '星门', author: '老鹰吃小鸡', origin: 'https://a.example', bookUrl: 'https://a.example/1' }],
    })
    expect(store.searchResults).toHaveLength(1)
    expect(store.searchSearchedCount).toBe(2)

    // Simulating remount after returning from ReaderView: same signature must NOT restart
    expect(store.executeSearch()).toBe(false)
    expect(searchBookMultiSSE).toHaveBeenCalledTimes(1)
    expect(store.searchResults).toHaveLength(1)
    expect(firstStream.close).not.toHaveBeenCalled()

    // Background SSE continues delivering results while away
    firstStream.emit('message', {
      searchedCount: 10,
      totalSources: 10,
      data: [{ name: '星门', author: '老鹰吃小鸡', origin: 'https://b.example', bookUrl: 'https://b.example/2' }],
    })
    firstStream.emit('end', { searchedCount: 10, totalSources: 10 })
    expect(store.searchResults).toHaveLength(2)
    expect(store.isSearching).toBe(false)

    // Explicit force re-search starts a new SSE stream
    expect(store.executeSearch({ force: true })).toBe(true)
    expect(searchBookMultiSSE).toHaveBeenCalledTimes(2)
    expect(store.searchResults).toHaveLength(0)

    // Clearing search closes the active stream and resets state
    store.clearSearch()
    expect(secondStream.close).toHaveBeenCalledTimes(1)
    expect(store.searchKey).toBe('')
    expect(store.searchResults).toHaveLength(0)
  })
})
