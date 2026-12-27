import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import {
  getBookshelfWithCacheInfo,
  getBookGroups,
  deleteBook as apiDeleteBook,
  deleteBooks as apiDeleteBooks,
  saveBookGroupId as apiSaveBookGroupId,
  saveBookGroup as apiSaveBookGroup,
  deleteBookGroup as apiDeleteBookGroup,
  saveBooks as apiSaveBooks,
} from '../api/bookshelf'
import { searchBookMultiSSE } from '../api/search'
import type { Book, BookGroup, SearchBook } from '../types'
import { deleteBrowserBookCache, listBrowserCacheSummary } from '../utils/browserCache'
import { isLocalBook } from '../utils/localBook'
import { clearRecentReadBooks, getRecentReadBookKey, loadRecentReadBooks, removeRecentReadBook } from '../utils/recentBooks'

export const useBookshelfStore = defineStore('bookshelf', () => {
  // ─── Bookshelf ───
  const books = ref<Book[]>([])
  const recentBooks = ref<Book[]>([])
  const loading = ref(false)
  const refreshing = ref(false)
  const sorting = ref(false)

  async function refreshRecentBooks() {
    const browserSummaries = await listBrowserCacheSummary().catch(() => [])
    const browserMap = new Map(browserSummaries.map((item) => [item.bookUrl, item.cachedChapterCount]))
    const shelfMap = new Map(books.value.map((book) => [getRecentReadBookKey(book), book]))
    recentBooks.value = loadRecentReadBooks().map((entry) => {
      const shelfBook = shelfMap.get(getRecentReadBookKey(entry))
      const merged = shelfBook
        ? {
            ...entry,
            ...shelfBook,
            recentReadAt: entry.recentReadAt,
            durChapterTime: entry.recentReadAt,
          }
        : entry
      return {
        ...merged,
        browserCachedChapterCount: isLocalBook(merged) ? 0 : browserMap.get(merged.bookUrl) || merged.browserCachedChapterCount || 0,
      }
    })
  }

  async function removeRecentBook(book: Pick<Book, 'bookUrl' | 'origin'>) {
    removeRecentReadBook(book)
    await refreshRecentBooks()
  }

  async function clearAllRecentBooks() {
    clearRecentReadBooks()
    await refreshRecentBooks()
  }

  async function fetchBooks() {
    loading.value = true
    try {
      const [serverBooks, browserSummaries] = await Promise.all([
        getBookshelfWithCacheInfo(),
        listBrowserCacheSummary().catch(() => []),
      ])
      const browserMap = new Map(browserSummaries.map((item) => [item.bookUrl, item.cachedChapterCount]))
      books.value = serverBooks.map((book) => ({
        ...book,
        browserCachedChapterCount: isLocalBook(book) ? 0 : browserMap.get(book.bookUrl) || 0,
      }))
      await refreshRecentBooks()
    } finally {
      loading.value = false
    }
  }

  async function refreshBooks() {
    refreshing.value = true
    try {
      const [serverBooks, browserSummaries] = await Promise.all([
        getBookshelfWithCacheInfo(),
        listBrowserCacheSummary().catch(() => []),
      ])
      const browserMap = new Map(browserSummaries.map((item) => [item.bookUrl, item.cachedChapterCount]))
      books.value = serverBooks.map((book) => ({
        ...book,
        browserCachedChapterCount: isLocalBook(book) ? 0 : browserMap.get(book.bookUrl) || 0,
      }))
      await refreshRecentBooks()
    } finally {
      refreshing.value = false
    }
  }

  async function removeBook(book: Book) {
    await apiDeleteBook(book)
    await deleteBrowserBookCache(book.bookUrl).catch(() => undefined)
    books.value = books.value.filter((b) => b.bookUrl !== book.bookUrl)
    await refreshRecentBooks()
  }

  // ─── Groups ───
  const groups = ref<BookGroup[]>([])
  const activeGroupId = ref<number>(-1) // -1 = all

  const displayGroups = computed(() => {
    const all: BookGroup = { groupId: -1, groupName: '全部' }
    const ungrouped: BookGroup = { groupId: 0, groupName: '未分组' }
    return [all, ...groups.value, ungrouped]
  })

  const filteredBooks = computed(() => {
    if (activeGroupId.value === -1) return books.value
    if (activeGroupId.value === 0) {
      return books.value.filter((b) => !b.group || b.group === 0)
    }
    return books.value.filter(
      (b) => b.group && (b.group & activeGroupId.value) !== 0
    )
  })

  async function fetchGroups() {
    try {
      groups.value = await getBookGroups()
    } catch {
      groups.value = []
    }
  }

  async function saveGroup(groupName: string, groupId = 0) {
    await apiSaveBookGroup({
      groupId,
      groupName,
      orderNo: groups.value.length,
    })
    await fetchGroups()
    return groups.value.find((group) => group.groupName === groupName)?.groupId || groupId
  }

  async function removeGroup(groupId: number) {
    await apiDeleteBookGroup(groupId)
    groups.value = groups.value.filter((group) => group.groupId !== groupId)
    books.value = books.value.map((book) => {
      if (book.group && (book.group & groupId) !== 0) {
        return { ...book, group: book.group & ~groupId }
      }
      return book
    })
  }

  // ─── Search ───
  const searchResults = ref<SearchBook[]>([])
  const isSearching = ref(false)
  const searchKey = ref('')
  const searchNonce = ref(0)
  const searchScope = ref<'all' | 'group' | 'source'>('all')
  const searchGroup = ref('')
  const searchSourceUrl = ref('')
  const searchSearchedCount = ref(0)
  const searchTotalSources = ref(0)
  const searchAggregateSameBook = ref(true)
  const searchScrollTop = ref(0)
  const lastExecutedSearchSignature = ref('')
  let searchEventSource: EventSource | null = null

  function buildSearchSignature() {
    return JSON.stringify([
      searchKey.value.trim(),
      searchNonce.value,
      searchScope.value,
      searchScope.value === 'group' ? searchGroup.value : '',
      searchScope.value === 'source' ? searchSourceUrl.value : '',
    ])
  }

  function closeSearchStream() {
    if (searchEventSource) {
      searchEventSource.close()
      searchEventSource = null
    }
  }

  function stopSearch() {
    closeSearchStream()
    isSearching.value = false
  }

  function executeSearch(options: {
    force?: boolean
    onErrorMessage?: (message: string) => void
  } = {}) {
    const key = searchKey.value.trim()
    if (!key) {
      closeSearchStream()
      searchResults.value = []
      isSearching.value = false
      searchSearchedCount.value = 0
      searchTotalSources.value = 0
      lastExecutedSearchSignature.value = ''
      return false
    }

    if (searchScope.value === 'group' && !searchGroup.value) {
      closeSearchStream()
      searchResults.value = []
      isSearching.value = false
      searchSearchedCount.value = 0
      searchTotalSources.value = 0
      return false
    }

    if (searchScope.value === 'source' && !searchSourceUrl.value) {
      closeSearchStream()
      searchResults.value = []
      isSearching.value = false
      searchSearchedCount.value = 0
      searchTotalSources.value = 0
      return false
    }

    const signature = buildSearchSignature()
    if (!options.force && signature === lastExecutedSearchSignature.value) {
      return false
    }

    closeSearchStream()
    lastExecutedSearchSignature.value = signature
    searchSearchedCount.value = 0
    searchTotalSources.value = 0
    searchResults.value = []
    searchScrollTop.value = 0
    isSearching.value = true

    const stream = searchBookMultiSSE({
      key,
      concurrentCount: 24,
      prioritizeExact: searchScope.value !== 'source',
      bookSourceGroup: searchScope.value === 'group' ? searchGroup.value : undefined,
      bookSourceUrl: searchScope.value === 'source' ? searchSourceUrl.value : undefined,
    })
    searchEventSource = stream

    stream.onmessage = (event) => {
      if (searchEventSource !== stream) return
      try {
        const data = JSON.parse(event.data)
        if (typeof data.searchedCount === 'number') searchSearchedCount.value = data.searchedCount
        if (typeof data.totalSources === 'number') searchTotalSources.value = data.totalSources
        if (data.data && Array.isArray(data.data) && data.data.length > 0) {
          const existing = new Set(searchResults.value.map((r) => `${r.origin}::${r.bookUrl}`))
          const newBooks = data.data.filter((book: SearchBook) => {
            const identity = `${book.origin}::${book.bookUrl}`
            if (existing.has(identity)) return false
            existing.add(identity)
            return true
          })
          if (newBooks.length > 0) {
            searchResults.value = [...searchResults.value, ...newBooks]
          }
        }
      } catch { /* skip */ }
    }

    stream.addEventListener('end', (event) => {
      if (searchEventSource !== stream) return
      try {
        const data = JSON.parse((event as MessageEvent).data || '{}')
        if (typeof data.searchedCount === 'number') searchSearchedCount.value = data.searchedCount
        if (typeof data.totalSources === 'number') searchTotalSources.value = data.totalSources
      } catch { /* ignore */ }
      isSearching.value = false
      closeSearchStream()
    })

    stream.addEventListener('error', (event) => {
      if (searchEventSource !== stream) return
      const rawData = (event as MessageEvent).data
      if (typeof rawData === 'string' && rawData.trim()) {
        try {
          const parsed = JSON.parse(rawData) as { errorMsg?: string }
          if (parsed.errorMsg) {
            options.onErrorMessage?.(parsed.errorMsg)
          }
        } catch { /* ignore */ }
      }
      isSearching.value = false
      closeSearchStream()
    })

    stream.onerror = () => {
      if (searchEventSource !== stream) return
      isSearching.value = false
      closeSearchStream()
    }

    return true
  }

  function startSearch(key: string, options: {
    scope?: 'all' | 'group' | 'source'
    group?: string
    sourceUrl?: string
  } = {}) {
    const nextKey = key.trim()
    if (!nextKey) {
      clearSearch()
      return
    }

    searchScope.value = options.scope || (options.sourceUrl ? 'source' : 'all')
    searchGroup.value = options.group || ''
    searchSourceUrl.value = options.sourceUrl || ''
    searchKey.value = nextKey
    searchScrollTop.value = 0
    searchNonce.value += 1
  }

  function clearSearch() {
    closeSearchStream()
    searchResults.value = []
    searchKey.value = ''
    isSearching.value = false
    searchScope.value = 'all'
    searchGroup.value = ''
    searchSourceUrl.value = ''
    searchSearchedCount.value = 0
    searchTotalSources.value = 0
    searchScrollTop.value = 0
    lastExecutedSearchSignature.value = ''
  }

  const isSearchMode = computed(() => searchKey.value.length > 0)

  // ─── Edit mode and Selection ───
  const editMode = ref(false)
  const selectedBookUrls = ref<Set<string>>(new Set())

  function toggleSelection(url: string) {
    if (selectedBookUrls.value.has(url)) {
      selectedBookUrls.value.delete(url)
    } else {
      selectedBookUrls.value.add(url)
    }
  }

  function selectAll() {
    filteredBooks.value.forEach(b => selectedBookUrls.value.add(b.bookUrl))
  }

  function clearSelection() {
    selectedBookUrls.value.clear()
  }

  async function bulkDelete() {
    const toDelete = books.value
      .filter(b => selectedBookUrls.value.has(b.bookUrl))
      .map(b => ({ bookUrl: b.bookUrl, origin: b.origin }))
    
    if (toDelete.length === 0) return
    await apiDeleteBooks(toDelete as Book[])
    await Promise.all(toDelete.map((book) => deleteBrowserBookCache(book.bookUrl).catch(() => undefined)))
    books.value = books.value.filter(b => !selectedBookUrls.value.has(b.bookUrl))
    clearSelection()
  }

  async function bulkSetGroup(groupId: number) {
    const urls = Array.from(selectedBookUrls.value)
    for (const url of urls) {
      await apiSaveBookGroupId(url, groupId)
    }
    // Refresh to get updated groups
    await fetchBooks()
    clearSelection()
  }

  async function reorderBooks(draggedUrl: string, targetUrl: string) {
    if (!draggedUrl || !targetUrl || draggedUrl === targetUrl) return

    const snapshot = books.value.slice()
    const fromIndex = snapshot.findIndex((book) => book.bookUrl === draggedUrl)
    const toIndex = snapshot.findIndex((book) => book.bookUrl === targetUrl)
    if (fromIndex === -1 || toIndex === -1 || fromIndex === toIndex) return

    const next = snapshot.slice()
    const [moved] = next.splice(fromIndex, 1)
    next.splice(toIndex, 0, moved)

    books.value = next
    sorting.value = true
    try {
      await apiSaveBooks(next)
    } catch (error) {
      books.value = snapshot
      throw error
    } finally {
      sorting.value = false
    }
  }

  async function moveBookToFront(bookUrl: string) {
    if (!bookUrl || books.value.length <= 1) return

    const snapshot = books.value.slice()
    const fromIndex = snapshot.findIndex((book) => book.bookUrl === bookUrl)
    if (fromIndex <= 0) return

    const next = snapshot.slice()
    const [moved] = next.splice(fromIndex, 1)
    next.unshift(moved)

    books.value = next
    sorting.value = true
    try {
      await apiSaveBooks(next)
    } catch (error) {
      books.value = snapshot
      throw error
    } finally {
      sorting.value = false
    }
  }

  return {
    books, recentBooks, loading, refreshing, sorting,
    fetchBooks, refreshBooks, removeBook,
    refreshRecentBooks, removeRecentBook, clearAllRecentBooks,
    groups, activeGroupId, displayGroups, filteredBooks,
    fetchGroups, saveGroup, removeGroup,
    searchResults, isSearching, searchKey, searchNonce,
    searchScope, searchGroup, searchSourceUrl,
    searchSearchedCount, searchTotalSources, searchAggregateSameBook, searchScrollTop,
    startSearch, executeSearch, stopSearch, clearSearch, isSearchMode,
    editMode,
    selectedBookUrls, toggleSelection, selectAll, clearSelection,
    bulkDelete, bulkSetGroup, reorderBooks, moveBookToFront,
  }
})
