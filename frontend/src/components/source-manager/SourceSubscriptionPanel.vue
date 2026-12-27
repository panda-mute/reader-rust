<template>
  <Transition name="fade">
    <div v-if="visible" class="subscription-backdrop" @click.self="$emit('close')">
      <section class="subscription-panel">
        <header class="subscription-header">
          <div>
            <h3>远程书源同步</h3>
            <p>支持直接粘贴 JSON 链接，或直接导入 Yiove 书源仓库（合集 / 单个书源）。</p>
          </div>
          <button class="icon-btn" type="button" title="关闭" @click="$emit('close')">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </header>

        <div class="remote-form">
          <input
            :value="remoteUrl"
            type="text"
            placeholder="输入远程书源 JSON 链接或 shuyuan.yiove.com 页面链接"
            @input="$emit('update:remoteUrl', ($event.target as HTMLInputElement).value)"
          />
          <button class="action-btn primary" type="button" :disabled="syncing" @click="$emit('sync')">
            {{ syncing ? '同步中...' : '立即同步' }}
          </button>
          <button class="action-btn" type="button" :disabled="syncing" @click="$emit('save')">保存订阅</button>
        </div>

        <section class="yiove-section">
          <div class="yiove-toolbar">
            <div class="yiove-tabs">
              <button
                type="button"
                class="mini-btn"
                :class="{ active: yioveKind === 'collections' }"
                @click="switchYioveKind('collections')"
              >
                Yiove 书源合集
              </button>
              <button
                type="button"
                class="mini-btn"
                :class="{ active: yioveKind === 'sources' }"
                @click="switchYioveKind('sources')"
              >
                Yiove 书源列表
              </button>
            </div>
            <div class="yiove-actions">
              <button
                type="button"
                class="mini-btn"
                :disabled="yioveLoading || syncing"
                @click="loadYioveCatalog"
              >
                {{ yioveLoading ? '加载中...' : '加载仓库' }}
              </button>
              <button
                type="button"
                class="mini-btn primary"
                :disabled="syncing"
                @click="importCurrentYiovePage"
              >
                导入本页全部
              </button>
            </div>
          </div>

          <div v-if="yioveError" class="yiove-error">{{ yioveError }}</div>

          <div v-if="yioveItems.length" class="yiove-list">
            <article v-for="item in yioveItems" :key="item.id" class="yiove-item">
              <div class="yiove-item-main">
                <div class="yiove-item-title">
                  <span>{{ item.name || item.bookSourceName || item.id }}</span>
                  <span v-if="typeof item.total === 'number'" class="yiove-badge">{{ item.total }} 源</span>
                </div>
                <p v-if="item.description || item.url || item.bookSourceUrl" class="yiove-item-desc">
                  {{ item.description || item.url || item.bookSourceUrl }}
                </p>
              </div>
              <button
                v-if="item.importUrl"
                class="mini-btn"
                type="button"
                :disabled="syncing"
                @click="$emit('sync-subscription', item.importUrl)"
              >
                {{ syncing ? '导入中' : '导入' }}
              </button>
            </article>
          </div>

          <div v-if="yioveItems.length" class="yiove-pager">
            <button
              class="mini-btn"
              type="button"
              :disabled="yioveLoading || yiovePage <= 1"
              @click="changeYiovePage(yiovePage - 1)"
            >
              上一页
            </button>
            <span class="yiove-page-info">第 {{ yiovePage }} / {{ yiovePages || 1 }} 页</span>
            <button
              class="mini-btn"
              type="button"
              :disabled="yioveLoading || (yiovePages > 0 && yiovePage >= yiovePages)"
              @click="changeYiovePage(yiovePage + 1)"
            >
              下一页
            </button>
          </div>
        </section>

        <div v-if="subscriptions.length" class="subscription-list">
          <div class="section-subtitle">已保存订阅</div>
          <article v-for="item in subscriptions" :key="item.url" class="subscription-item">
            <div class="subscription-main">
              <span class="subscription-url">{{ item.url }}</span>
              <span v-if="item.lastSyncedAt" class="subscription-time">上次同步 {{ formatTime(item.lastSyncedAt) }}</span>
            </div>
            <div class="subscription-actions">
              <button class="mini-btn" type="button" :disabled="syncing" @click="$emit('sync-subscription', item.url)">
                {{ syncing ? '同步中' : '同步' }}
              </button>
              <button class="mini-btn danger" type="button" :disabled="syncing" @click="$emit('remove-subscription', item.url)">
                删除
              </button>
            </div>
          </article>
        </div>
        <div v-else class="subscription-empty">还没有保存的远程订阅。</div>
      </section>
    </div>
  </Transition>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { getYioveCatalog, type YioveCatalogItem } from '../../api/source'

export type SourceSubscription = {
  url: string
  lastSyncedAt?: number
}

const props = defineProps<{
  visible: boolean
  remoteUrl: string
  subscriptions: SourceSubscription[]
  syncing?: boolean
}>()

const emit = defineEmits<{
  'update:remoteUrl': [value: string]
  sync: []
  save: []
  'sync-subscription': [url: string]
  'remove-subscription': [url: string]
  close: []
}>()

const yioveKind = ref<'collections' | 'sources'>('collections')
const yiovePage = ref(1)
const yiovePageSize = 20
const yiovePages = ref(1)
const yioveItems = ref<YioveCatalogItem[]>([])
const yioveLoading = ref(false)
const yioveError = ref('')

async function loadYioveCatalog() {
  yioveLoading.value = true
  yioveError.value = ''
  try {
    const res = await getYioveCatalog({
      kind: yioveKind.value,
      page: yiovePage.value,
      pageSize: yiovePageSize,
    })
    yioveItems.value = Array.isArray(res.items) ? res.items : []
    yiovePages.value = res.pages || 1
  } catch (e: unknown) {
    yioveError.value = (e as Error).message || '加载 Yiove 书源仓库失败'
  } finally {
    yioveLoading.value = false
  }
}

function switchYioveKind(kind: 'collections' | 'sources') {
  if (yioveKind.value === kind && yioveItems.value.length > 0) return
  yioveKind.value = kind
  yiovePage.value = 1
  void loadYioveCatalog()
}

function changeYiovePage(page: number) {
  if (page < 1) return
  yiovePage.value = page
  void loadYioveCatalog()
}

function importCurrentYiovePage() {
  const path = yioveKind.value === 'collections' ? 'book-source-collections' : 'book-sources'
  const url = `https://shuyuan.yiove.com/${path}?page=${yiovePage.value}&page_size=${yiovePageSize}`
  emit('sync-subscription', url)
}

watch(
  () => props.visible,
  (visible) => {
    if (visible && yioveItems.value.length === 0 && !yioveLoading.value) {
      void loadYioveCatalog()
    }
  },
)

function formatTime(ts: number) {
  return new Date(ts).toLocaleString()
}
</script>

<style scoped>
.subscription-backdrop {
  position: fixed;
  inset: 0;
  z-index: calc(var(--z-modal) + 1);
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(0, 0, 0, 0.28);
}

.subscription-panel {
  width: min(760px, 100%);
  max-height: min(84vh, 780px);
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 20px;
  border: 1px solid var(--color-border-light);
  border-radius: var(--radius-xl);
  background: var(--color-bg-elevated);
  box-shadow: var(--shadow-xl);
  overflow: auto;
}

.subscription-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
}

.subscription-header h3 {
  margin: 0;
  font-size: 17px;
}

.subscription-header p {
  margin-top: 6px;
  color: var(--color-text-tertiary);
  font-size: 13px;
}

.remote-form {
  display: flex;
  gap: 10px;
}

.remote-form input {
  flex: 1;
  min-width: 0;
  min-height: 40px;
  padding: 0 12px;
  border: 1px solid var(--color-border);
  border-radius: var(--radius-md);
  background: var(--color-bg);
}

.yiove-section {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px;
  border: 1px solid var(--color-border-light);
  border-radius: var(--radius-lg);
  background: var(--color-bg);
}

.yiove-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.yiove-tabs,
.yiove-actions {
  display: flex;
  gap: 8px;
}

.yiove-error {
  font-size: 12px;
  color: var(--color-danger);
}

.yiove-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 260px;
  overflow: auto;
}

.yiove-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  border: 1px solid var(--color-border-light);
  border-radius: var(--radius-md);
  background: var(--color-bg-elevated);
}

.yiove-item-main {
  min-width: 0;
  flex: 1;
}

.yiove-item-title {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
  font-weight: 600;
}

.yiove-badge {
  padding: 1px 6px;
  border-radius: var(--radius-full);
  background: var(--color-primary-bg);
  color: var(--color-primary);
  font-size: 11px;
  font-weight: 500;
  white-space: nowrap;
}

.yiove-item-desc {
  margin: 4px 0 0;
  font-size: 12px;
  color: var(--color-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.yiove-pager {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 12px;
}

.yiove-page-info {
  font-size: 12px;
  color: var(--color-text-secondary);
}

.section-subtitle {
  font-size: 12px;
  font-weight: 600;
  color: var(--color-text-secondary);
}

.subscription-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.subscription-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px;
  border: 1px solid var(--color-border-light);
  border-radius: var(--radius-lg);
  background: var(--color-bg);
}

.subscription-main {
  min-width: 0;
  display: flex;
  flex-direction: column;
}

.subscription-url {
  font-size: 13px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.subscription-time,
.subscription-empty {
  margin-top: 4px;
  color: var(--color-text-tertiary);
  font-size: 12px;
}

.subscription-actions {
  display: flex;
  gap: 8px;
}

.action-btn,
.mini-btn,
.icon-btn {
  border: 1px solid var(--color-border);
  border-radius: var(--radius-md);
  background: transparent;
  transition: all var(--duration-fast);
}

.action-btn {
  min-height: 40px;
  padding: 0 12px;
  font-size: 13px;
  white-space: nowrap;
}

.action-btn.primary,
.mini-btn.primary,
.mini-btn.active {
  background: var(--color-primary);
  border-color: var(--color-primary);
  color: #fff;
}

.mini-btn {
  min-height: 32px;
  padding: 0 10px;
  font-size: 12px;
  white-space: nowrap;
}

.mini-btn.danger {
  color: var(--color-danger);
  border-color: rgba(245, 34, 45, 0.2);
}

.action-btn:disabled,
.mini-btn:disabled {
  opacity: 0.52;
  cursor: not-allowed;
}

.icon-btn {
  width: 34px;
  height: 34px;
  display: flex;
  align-items: center;
  justify-content: center;
}

.icon-btn svg {
  width: 16px;
  height: 16px;
}

.action-btn:hover:not(:disabled),
.mini-btn:hover:not(:disabled),
.icon-btn:hover {
  background: var(--color-bg-hover);
}

.action-btn.primary:hover:not(:disabled),
.mini-btn.primary:hover:not(:disabled),
.mini-btn.active:hover:not(:disabled) {
  background: var(--color-primary-dark);
}

.fade-enter-active,
.fade-leave-active {
  transition: opacity var(--duration-normal) var(--ease-out);
}

.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

@media (max-width: 640px) {
  .subscription-backdrop {
    align-items: stretch;
    padding: 12px;
  }

  .remote-form,
  .subscription-item,
  .yiove-item {
    flex-direction: column;
    align-items: stretch;
  }
}
</style>
