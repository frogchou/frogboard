import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { ChevronRight, ClipboardList, FileImage } from 'lucide-react'
import { errorText, native, type Input } from '../desktop'
import { useNotify } from '../feedback/Feedback'

type Row = { id: number; kind: Input['kind']; recordedAt: number; preview: string }
const time = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'short', timeStyle: 'medium' })

export default function ClipboardRecords({ onRestore }: {
  onRestore: (input: Input, id: number) => void
}) {
  const [rows, setRows] = useState<Row[] | null>(null)
  const [failed, setFailed] = useState(false)
  const selection = useRef(0)
  const notify = useNotify()

  useEffect(() => {
    if (!native) return
    let live = true
    let loading = false
    let pending = false
    let unlisten: (() => void) | undefined
    async function refresh() {
      if (!live) return
      if (loading) { pending = true; return }
      loading = true
      try {
        const next = await invoke<Row[]>('list_clipboard_records')
        if (live) { setRows(next); setFailed(false) }
      } catch {
        if (live) setFailed(true)
      } finally {
        loading = false
        if (pending) { pending = false; void refresh() }
      }
    }
    // Register before querying, so a copy during initial load isn't missed.
    void listen('frog-clipboard-records', () => void refresh()).then(stop => {
      if (!live) { stop(); return }
      unlisten = stop
      void refresh()
    }).catch(() => { if (live) setFailed(true) })
    return () => { live = false; selection.current++; unlisten?.() }
  }, [])

  async function restore(id: number) {
    const token = ++selection.current
    try {
      const input = await invoke<Input>('load_clipboard_record', { id })
      if (token === selection.current) onRestore(input, id)
    } catch (e) {
      if (token === selection.current) notify(errorText(e))
    }
  }

  return <div className="history-view">
    <div className="title-line"><div><h1>剪切板记录</h1><p>自动保存在本机的最近 60 条文字和图片</p></div></div>
    {!native ? <p>请在 Windows 桌面版使用剪切板记录。</p> :
      failed ? <p role="status">无法读取剪切板记录，请重新打开此页面。</p> :
      rows === null ? <p role="status">正在读取…</p> :
      rows.length === 0 ? <div className="history-empty"><ClipboardList size={28}/><p>还没有剪切板记录</p></div> :
      <ul className="history-list">{rows.map(row => <li key={row.id}>
        <button onClick={() => void restore(row.id)}>
          <span className="history-summary">
            {row.kind === 'text' ? <span className="history-text">{row.preview}</span> :
              <span className="history-image-placeholder"><FileImage size={20}/>图片</span>}
            <span className="history-meta"><span>{row.kind === 'text' ? '文字' : '图片'}</span>
              <time dateTime={new Date(row.recordedAt).toISOString()}>{time.format(row.recordedAt)}</time>
            </span>
          </span>
          <ChevronRight size={15}/>
        </button>
      </li>)}</ul>}
  </div>
}
