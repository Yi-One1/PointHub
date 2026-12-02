/**
 * 网页登录态的时间说明（纯函数，不依赖 React）。
 *
 * 为什么单独一个文件：这段逻辑要能被 `node --test` 直接跑（Node 22 默认支持
 * 类型擦除），而不是只靠「读源码找字符串」那种断言。
 *
 * 为什么不显示「几点到期」：门户的 Cookie 里既有会话 Cookie 也有埋点 Cookie，
 * 取最早会说早、取最晚会说晚，两种都是在编一个假期限（D49）。这里只说两件能
 * 证实的事——什么时候登录的、最近一次成功读取是什么时候。
 */

/** 超过这么久没成功读到官方明细，就提示「可能已过期」。 */
export const WEB_SESSION_STALE_HOURS = 24;

export interface WebSessionHint {
  text: string;
  /** warn：需要用户动手；ok：一切正常，只是告诉他登录在什么时候 */
  tone: "ok" | "warn";
}

/** `12-02 09:35`：网页登录这类跨天信息必须带日期，只写时分会被读成今天。 */
export function sessionStamp(ts: number): string {
  const d = new Date(ts * 1000);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mi = String(d.getMinutes()).padStart(2, "0");
  return `${mm}-${dd} ${hh}:${mi}`;
}

/**
 * 生成一句话说明；没有网页登录态（`loginAt` 为空）时返回 null，交给其它提示。
 *
 * 两个时间都是 epoch **秒**。
 */
export function webSessionHint(
  loginAt: number | null | undefined,
  lastOkAt: number | null | undefined,
  now: number,
): WebSessionHint | null {
  if (!loginAt) return null;
  // 两个时间都是「秒」，阈值也必须按秒算（写成毫秒会永远不触发）。
  const staleSecs = WEB_SESSION_STALE_HOURS * 3600;
  const login = sessionStamp(loginAt);
  // 早于本次登录的成功读取属于上一次会话，不能拿来证明这次还有效。
  const ok = lastOkAt && lastOkAt >= loginAt ? lastOkAt : null;
  if (!ok) {
    return {
      tone: "warn",
      text: `网页登录于 ${login}，之后还没有成功读到官方明细，登录态可能已过期`,
    };
  }
  if (now - ok > staleSecs) {
    return {
      tone: "warn",
      text: `网页登录于 ${login}，最近一次成功读取是 ${sessionStamp(ok)}（超过 ${WEB_SESSION_STALE_HOURS} 小时），可能已过期`,
    };
  }
  return { tone: "ok", text: `网页登录于 ${login} · 最近读取 ${sessionStamp(ok)}` };
}
