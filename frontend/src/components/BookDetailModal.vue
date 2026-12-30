<template>
  <Teleport to="body">
    <Transition name="fade">
      <div v-if="modelValue" class="modal-overlay" @click="close"></div>
    </Transition>
    <Transition name="scale">
      <div v-if="modelValue && book" class="modal-container" @click.self="close">
        <div class="detail-modal">
          <button class="modal-close" @click="close">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>

          <!-- Book Header -->
          <div class="book-header">
            <div class="book-cover-lg">
              <img
                v-if="coverSrc"
                :src="coverSrc"
                :alt="displayBook.name"
                @error="coverFailed = true"
              />
              <div v-else class="cover-placeholder-lg">
                <span>{{ displayBook.name }}</span>
              </div>
            </div>
            <div class="book-header-info">
              <h2>{{ displayBook.name }}</h2>
              <p class="author">{{ displayBook.author || '未知作者' }}</p>
              <div class="book-tags">
                <span v-if="displayBook.kind" class="tag">{{ displayBook.kind }}</span>
                <span v-if="chapters.length || (displayBook as Book).totalChapterNum" class="tag">
                  共{{ chapters.length || (displayBook as Book).totalChapterNum }}章
                </span>
                <span v-if="(displayBook as Book).originName" class="tag origin">{{ (displayBook as Book).originName }}</span>
              </div>
              <p v-if="(displayBook as Book).durChapterTitle" class="progress">
                已读至：{{ (displayBook as Book).durChapterTitle }}
              </p>
            </div>
          </div>

          <!-- Intro -->
          <div v-if="displayBook.intro" class="book-intro">
            <h3>简介</h3>
            <p>{{ displayBook.intro }}</p>
          </div>

          <!-- Chapters -->
          <div class="chapter-section" v-if="chapters.length > 0">
            <h3>目录 ({{ chapters.length }})</h3>
            <div class="chapter-list">
              <div
                v-for="(chapter, i) in displayChapters"
                :key="chapter.url"
                class="chapter-item"
                :class="{ current: i === (displayBook as Book).durChapterIndex }"
                @click="readChapter(i)"
              >
                <span class="chapter-index">{{ i + 1 }}</span>
                <span class="chapter-title">{{ chapter.title }}</span>
              </div>
            </div>
            <button
              v-if="chapters.length > 50 && !showAllChapters"
              class="show-more-btn"
              @click="showAllChapters = true"
            >
              显示全部 {{ chapters.length }} 章
            </button>
          </div>
          <div v-else-if="chaptersLoading" class="chapter-loading">
            <div class="loading-spinner"></div>
            加载目录中...
          </div>
          <div v-else-if="chaptersError" class="chapter-error">
            <span>{{ chaptersError }}</span>
            <button class="retry-inline-btn" type="button" @click="loadBookDetails">重试</button>
          </div>

          <!-- Actions -->
          <div class="modal-actions">
            <button class="action-btn primary" :disabled="opening" @click="startReading">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" width="18" height="18">
                <path d="M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z" />
                <path d="M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z" />
              </svg>
              {{ opening ? '正在打开...' : ((displayBook as Book).durChapterIndex ? '继续阅读' : '开始阅读') }}
            </button>
            <button v-if="!isOnShelf" class="action-btn" type="button" :disabled="addingToShelf" @click="addToShelf">
              {{ addingToShelf ? '加入中...' : '加入书架' }}
            </button>
            <button class="action-btn" @click="openAiBook">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" width="18" height="18">
                <path d="M12 2v4" />
                <path d="M12 18v4" />
                <path d="M2 12h4" />
                <path d="M18 12h4" />
                <circle cx="12" cy="12" r="3" />
              </svg>
              AI资料
            </button>
            <button class="action-btn" @click="close">关闭</button>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { ref, watch, computed } from 'vue'
import { useRouter } from 'vue-router'
import { getBookInfo, getCoverUrl, getChapterList, saveBook } from '../api/bookshelf'
import { useAppStore } from '../stores/app'
import { useBookshelfStore } from '../stores/bookshelf'
import { useReaderStore } from '../stores/reader'
import type { Book, SearchBook, BookChapter } from '../types'

const props = defineProps<{
  modelValue: boolean
  book: Book | SearchBook | null
}>()

const emit = defineEmits<{
  'update:modelValue': [value: boolean]
}>()

const router = useRouter()
const appStore = useAppStore()
const readerStore = useReaderStore()
const shelfStore = useBookshelfStore()

const coverFailed = ref(false)
const chapters = ref<BookChapter[]>([])
const chaptersLoading = ref(false)
const chaptersError = ref('')
const showAllChapters = ref(false)
const enrichedInfo = ref<Book | null>(null)
const opening = ref(false)
const addingToShelf = ref(false)

const displayBook = computed<Book | SearchBook>(() => {
  const base = props.book as Book
  if (!enrichedInfo.value) return base
  return {
    ...base,
    name: base.name || enrichedInfo.value.name,
    author: base.author || enrichedInfo.value.author,
    intro: base.intro || enrichedInfo.value.intro,
    coverUrl: base.coverUrl || enrichedInfo.value.coverUrl,
    kind: base.kind || enrichedInfo.value.kind,
    tocUrl: base.tocUrl || enrichedInfo.value.tocUrl,
    originName: base.originName || enrichedInfo.value.originName,
  }
})

const isOnShelf = computed(() => {
  if (!props.book) return false
  return shelfStore.books.some((item) => item.bookUrl === props.book?.bookUrl)
})

const coverSrc = computed(() => {
  if (coverFailed.value || !props.book) return ''
  const url = (displayBook.value as Book).customCoverUrl || displayBook.value.coverUrl
  return url ? getCoverUrl(url) : ''
})

const displayChapters = computed(() => {
  if (showAllChapters.value) return chapters.value
  return chapters.value.slice(0, 50)
})

async function loadBookDetails() {
  if (!props.book) return
  const b = props.book as Book
  chaptersLoading.value = true
  chaptersError.value = ''
  const needInfo = !b.intro || !b.coverUrl || !b.author
  try {
    const [chapterList, info] = await Promise.all([
      getChapterList({
        bookUrl: b.bookUrl,
        bookSourceUrl: b.origin,
      }),
      needInfo ? getBookInfo(b.bookUrl, b.origin).catch(() => null) : Promise.resolve(null),
    ])
    if (info) {
      enrichedInfo.value = info
    }
    chapters.value = chapterList
    if (!chapterList.length) {
      chaptersError.value = '未能解析到章节目录'
    }
  } catch (e: unknown) {
    chapters.value = []
    chaptersError.value = (e as Error).message || '加载目录失败'
  } finally {
    chaptersLoading.value = false
  }
}

watch(() => props.modelValue, async (visible) => {
  if (visible && props.book) {
    coverFailed.value = false
    showAllChapters.value = false
    enrichedInfo.value = null
    chapters.value = []
    await loadBookDetails()
  }
})

function close() {
  emit('update:modelValue', false)
}

async function addToShelf() {
  if (!props.book || addingToShelf.value) return
  addingToShelf.value = true
  try {
    const b = displayBook.value as Book
    await saveBook({
      name: b.name,
      author: b.author,
      bookUrl: b.bookUrl,
      origin: b.origin,
      coverUrl: b.coverUrl,
      intro: b.intro,
      kind: b.kind,
      tocUrl: b.tocUrl,
    })
    appStore.showToast(`"${b.name}" 已加入书架`, 'success')
    await shelfStore.fetchBooks().catch(() => undefined)
  } catch (e: unknown) {
    appStore.showToast((e as Error).message || '加入书架失败', 'error')
  } finally {
    addingToShelf.value = false
  }
}

async function startReading() {
  if (!props.book || opening.value) return
  const b = displayBook.value as Book
  opening.value = true
  try {
    await shelfStore.moveBookToFront(b.bookUrl).catch(() => undefined)
    if (!(await readerStore.loadBook(b))) return
    if (!readerStore.chapters.length) {
      appStore.showToast('未能从该书源解析到章节目录', 'warning')
      return
    }
    const targetIndex = Math.max(0, Math.min(b.durChapterIndex || 0, readerStore.chapters.length - 1))
    await readerStore.loadChapter(targetIndex)
    close()
    router.push('/reader')
  } catch (e: unknown) {
    appStore.showToast((e as Error).message || '打开书籍失败', 'error')
  } finally {
    opening.value = false
  }
}

async function readChapter(index: number) {
  if (!props.book || opening.value) return
  const b = displayBook.value as Book
  opening.value = true
  try {
    await shelfStore.moveBookToFront(b.bookUrl).catch(() => undefined)
    if (!(await readerStore.loadBook(b))) return
    if (!readerStore.chapters.length) {
      appStore.showToast('未能从该书源解析到章节目录', 'warning')
      return
    }
    const targetIndex = Math.max(0, Math.min(index, readerStore.chapters.length - 1))
    await readerStore.loadChapter(targetIndex)
    close()
    router.push('/reader')
  } catch (e: unknown) {
    appStore.showToast((e as Error).message || '加载章节失败', 'error')
  } finally {
    opening.value = false
  }
}

function openAiBook() {
  if (!props.book) return
  const b = props.book as Book
  close()
  router.push({
    name: 'ai-book',
    query: { bookUrl: b.bookUrl },
  })
}
</script>

<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.5);
  z-index: var(--z-overlay);
  backdrop-filter: blur(4px);
}

.modal-container {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal);
  display: flex;
  align-items: center;
  justify-content: center;
  padding:
    calc(var(--space-6) + var(--safe-area-top))
    calc(var(--space-6) + var(--safe-area-right))
    calc(var(--space-6) + var(--safe-area-bottom))
    calc(var(--space-6) + var(--safe-area-left));
  overflow-y: auto;
  -webkit-overflow-scrolling: touch;
}

.detail-modal {
  width: 100%;
  max-width: 600px;
  max-height: min(85vh, calc(var(--app-height, 100dvh) - var(--safe-area-top) - var(--safe-area-bottom) - 32px));
  overflow-y: auto;
  -webkit-overflow-scrolling: touch;
  background: var(--color-bg-elevated);
  border-radius: var(--radius-xl);
  padding: var(--space-8);
  position: relative;
  box-shadow: var(--shadow-xl);
}

.modal-close {
  position: absolute;
  top: max(var(--space-4), calc(var(--safe-area-top) * 0.35));
  right: var(--space-4);
  width: 32px;
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: var(--radius-md);
  color: var(--color-text-tertiary);
  transition: all var(--duration-fast);
  z-index: 1;
}

.modal-close:hover {
  background: var(--color-bg-hover);
  color: var(--color-text);
}

.modal-close svg {
  width: 18px;
  height: 18px;
}

.book-header {
  display: flex;
  gap: var(--space-5);
  margin-bottom: var(--space-6);
}

.book-cover-lg {
  width: 120px;
  height: 160px;
  flex-shrink: 0;
  border-radius: var(--radius-md);
  overflow: hidden;
  background: var(--color-bg-sunken);
  box-shadow: var(--shadow-md);
}

.book-cover-lg img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.cover-placeholder-lg {
  width: 100%;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  background: linear-gradient(135deg, var(--color-primary-bg), var(--color-bg-sunken));
  padding: var(--space-3);
  text-align: center;
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--color-primary);
}

.book-header-info {
  flex: 1;
  min-width: 0;
}

.book-header-info h2 {
  font-size: var(--text-xl);
  font-weight: 700;
  margin-bottom: var(--space-2);
  line-height: var(--leading-tight);
}

.author {
  color: var(--color-text-secondary);
  font-size: var(--text-sm);
  margin-bottom: var(--space-3);
}

.book-tags {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  margin-bottom: var(--space-3);
}

.tag {
  padding: 2px var(--space-2);
  background: var(--color-bg-sunken);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}

.tag.origin {
  background: var(--color-primary-bg);
  color: var(--color-primary);
}

.progress {
  font-size: var(--text-sm);
  color: var(--color-primary);
}

.book-intro {
  margin-bottom: var(--space-6);
}

.book-intro h3 {
  font-size: var(--text-base);
  font-weight: 600;
  margin-bottom: var(--space-2);
}

.book-intro p {
  font-size: var(--text-sm);
  color: var(--color-text-secondary);
  line-height: var(--leading-relaxed);
  white-space: pre-wrap;
}

.chapter-section h3 {
  font-size: var(--text-base);
  font-weight: 600;
  margin-bottom: var(--space-3);
}

.chapter-list {
  max-height: 300px;
  overflow-y: auto;
  -webkit-overflow-scrolling: touch;
  border: 1px solid var(--color-border-light);
  border-radius: var(--radius-md);
}

@media (max-width: 768px) {
  .detail-modal {
    padding: var(--space-6);
    border-radius: 20px;
  }
}

.chapter-item {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-3);
  cursor: pointer;
  transition: background var(--duration-fast);
  font-size: var(--text-sm);
  border-bottom: 1px solid var(--color-divider);
}

.chapter-item:last-child {
  border-bottom: none;
}

.chapter-item:hover {
  background: var(--color-bg-hover);
}

.chapter-item.current {
  color: var(--color-primary);
  background: var(--color-primary-bg);
}

.chapter-index {
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  min-width: 28px;
}

.chapter-title {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.show-more-btn {
  width: 100%;
  padding: var(--space-3);
  text-align: center;
  color: var(--color-primary);
  font-size: var(--text-sm);
  font-weight: 500;
  margin-top: var(--space-2);
  border-radius: var(--radius-md);
  transition: background var(--duration-fast);
}

.show-more-btn:hover {
  background: var(--color-primary-bg);
}

.chapter-loading,
.chapter-error {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-6);
  color: var(--color-text-tertiary);
  font-size: var(--text-sm);
}

.chapter-error {
  color: var(--color-danger);
}

.retry-inline-btn {
  padding: 4px 10px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border);
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
}

.loading-spinner {
  width: 18px;
  height: 18px;
  border: 2px solid var(--color-border);
  border-top-color: var(--color-primary);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

.modal-actions {
  display: flex;
  gap: var(--space-3);
  margin-top: var(--space-6);
  padding-top: var(--space-5);
  border-top: 1px solid var(--color-divider);
}

.action-btn {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-3);
  border-radius: var(--radius-md);
  font-size: var(--text-sm);
  font-weight: 600;
  border: 1px solid var(--color-border);
  background: var(--color-bg);
  transition: all var(--duration-fast);
}

.action-btn:hover {
  background: var(--color-bg-hover);
}

.action-btn.primary {
  background: var(--color-primary);
  color: white;
  border-color: var(--color-primary);
}

.action-btn.primary:hover {
  background: var(--color-primary-dark);
}
</style>
