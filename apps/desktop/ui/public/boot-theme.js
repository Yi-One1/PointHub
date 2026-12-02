/*
 * 首帧主题：在 React 挂载前把 data-theme 定下来。
 *
 * React 的 useTheme 要等组件跑起来才生效，深色主题的用户会先看到一帧浅色底。
 * 这里只读一个键，不做别的；读不到就交给 CSS 的 prefers-color-scheme 兜底。
 * 单独成文件是因为 CSP 是 script-src 'self'，内联脚本会被拦。
 */
(function () {
  try {
    var t = localStorage.getItem("ph.theme");
    if (t === "dark" || t === "light") {
      document.documentElement.dataset.theme = t;
    }
  } catch (e) {
    /* 隐私模式或配额问题：交给媒体查询 */
  }
})();
