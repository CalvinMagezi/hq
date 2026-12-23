import { useEffect, useState } from 'react'
import { highlightCode, loadHighlighter } from '~/lib/highlighter'
import { toastAlert } from '~/lib/toast'
import { t } from '~/strings'

export function CodeViewer({ content, path }: { content: string; path: string }) {
    const [html, setHtml] = useState<string>('')
    const [copied, setCopied] = useState(false)

    const isTruncated = content.includes('...[TRUNCATED: File exceeds 500KB]...')
    const cleanContent = content.replace('\n\n...[TRUNCATED: File exceeds 500KB]...', '')

    useEffect(() => {
        let active = true
        const ext = path.split('.').pop()?.toLowerCase() || 'text'

        // map extensions to shiki langs
        const langMap: Record<string, string> = {
            'ts': 'typescript',
            'tsx': 'tsx',
            'js': 'javascript',
            'jsx': 'jsx',
            'json': 'json',
            'yml': 'yaml',
            'yaml': 'yaml',
            'sh': 'bash',
            'py': 'python',
            'go': 'go',
            'rs': 'rust',
            'html': 'html',
            'css': 'css',
            'sql': 'sql',
            'md': 'markdown'
        }
        const lang = langMap[ext] || 'text'

        loadHighlighter().then(() => {
            if (!active) return
            // Null when the highlighter could not be had or does not know the language: plain text then.
            const coloured = highlightCode(cleanContent, lang)
            setHtml(coloured ?? `<pre><code>${cleanContent.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')}</code></pre>`)
        })

        return () => { active = false }
    }, [cleanContent, path])

    const copyToClipboard = () => {
        navigator.clipboard.writeText(cleanContent).then(
            () => {
                setCopied(true)
                setTimeout(() => setCopied(false), 2000)
            },
            () => toastAlert(t('code_viewer_copy_failed')),
        )
    }

    return (
        <div className="cv">
            <div className="cv-head">
                <span>{path.split('/').pop()}</span>
                <button type="button" className="a-btn compact secondary" onClick={copyToClipboard}>
                    {t(copied ? 'chat_copied' : 'chat_copy')}
                </button>
            </div>
            {isTruncated && <p className="a-body-sm a-warn-t cv-cut">{t('code_viewer_cut')}</p>}
            {html ? <div className="cv-code" dangerouslySetInnerHTML={{ __html: html }} /> : <span role="status" className="a-skel t" aria-label={t('notes_viewer_loading')} />}
        </div>
    )
}
