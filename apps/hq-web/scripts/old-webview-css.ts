// CSS for an older browser engine. The WebView on some tablets (Huawei ships its own) predates
// container queries (Chrome 105), so it dropped every `@container app` rule and drew the phone
// layout at any width: no rail, no panes, one bar stretched across the screen.
//
// `.a-app`, the `app` container, fills the window, so a media query says the same thing there. The
// copies sit behind `@supports not`, and a browser that has container queries reads none of them.
import type { PluginCreator } from 'postcss'

const APP_QUERY = /^app\s+(\(.*\))$/

export const oldWebViewCss: PluginCreator<void> = () => ({
  postcssPlugin: 'hq-old-webview-css',
  OnceExit(root, { postcss }) {
    root.walkAtRules('container', (rule) => {
      const query = APP_QUERY.exec(rule.params.trim())?.[1]
      if (!query) return
      const media = postcss.atRule({ name: 'media', params: query })
      media.append((rule.nodes ?? []).map((node) => node.clone()))
      // Container width units are unknown there too; the app's width is the window's.
      media.walkDecls((decl) => { decl.value = decl.value.replace(/(\d)cq[iw]\b/g, '$1vw') })
      const supports = postcss.atRule({ name: 'supports', params: 'not (container-type: inline-size)' })
      supports.append(media)
      rule.after(supports)
    })
    // `dvh` is Chrome 108. Without a `vh` line before it, a full-height box has no height at all.
    root.walkDecls((decl) => {
      if (/\ddvh\b/.test(decl.value)) decl.cloneBefore({ value: decl.value.replace(/(\d)dvh\b/g, '$1vh') })
    })
  },
})
oldWebViewCss.postcss = true
