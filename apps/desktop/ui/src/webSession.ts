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
 * 生成一句话说明；没有网页登录态（`loginAt` 为空且 `hasCookie` 为假）时返回 null，
 * 交给其它提示。
 *
 * 三个时间参数里，前两个是 epoch **秒**。
 *
 * `hasCookie` 只在一种情况下有用：0.22.1 之前登录过的账号存了 Cookie、没存登录
 * 时间。那时不能当作「没登录」——会话可能还有效、官方明细也读得到——只能如实说明
 * 「时间没记下来」，否则用户会以为提示坏了。
 */
export function webSessionHint(
  loginAt: number | null | undefined,
  lastOkAt: number | null | undefined,
  now: number,
  hasCookie = false,
): WebSessionHint | null {
  // 两个时间都是「秒」，阈值也必须按秒算（写成毫秒会永远不触发）。
  const staleSecs = WEB_SESSION_STALE_HOURS * 3600;
  // 早于本次登录的成功读取属于上一次会话，不能拿来证明这次还有效。
  const ok = lastOkAt && (!loginAt || lastOkAt >= loginAt) ? lastOkAt : null;

  if (!loginAt) {
    if (!hasCookie) return null;
    if (!ok) {
      return {
        tone: "warn",
        text: "网页登录时间未记录（旧版本登录），之后还没有成功读到官方明细，登录态可能已过期",
      };
    }
    if (now - ok > staleSecs) {
      return {
        tone: "warn",
        text: `网页登录时间未记录（旧版本登录），最近一次成功读取是 ${sessionStamp(ok)}（超过 ${WEB_SESSION_STALE_HOURS} 小时），可能已过期`,
      };
    }
    return {
      tone: "ok",
      text: `网页登录时间未记录（旧版本登录）· 最近读取 ${sessionStamp(ok)}`,
    };
  }

  const login = sessionStamp(loginAt);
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

/** 明细页登录行要显示什么。抽成纯函数只为一件事：这一行的取舍能被直接断言。 */
export interface LoginRowInput {
  /** 失败原因（身份不一致、接口报错），优先级最高 */
  note?: string | null;
  session: WebSessionHint | null;
  /** 这一行是否有「网页登录 / 重新登录」按钮 */
  needButton: boolean;
  /** 只有官方每日合计，没有按对话明细 */
  dailyAggregate: boolean;
  /** 登录窗口正在等待用户操作 */
  busy: boolean;
  /** 登录过程中的即时消息（打开窗口、成功、失败） */
  message?: string | null;
}

export interface LoginRowText {
  text: string;
  /** true 用警示色，false 用灰色说明色 */
  warn: boolean;
}

/**
 * 一行只留一条信息，取舍顺序：
 * 失败原因 > 登录进行中 > 过期提醒 > 每日合计说明 > 登录时间 > 结果消息。
 *
 * 「登录时间」排在每日合计之后，是因为 Qoder 这类账号更需要先解释「为什么看不到
 * 对话明细」。但**只要没有更高优先级的信息，登录时间就必须显示**——这是 v1 的 bug：
 * 当时只在「没数据」或「可能过期」时才显示，正常拿到数据反而什么都不说。
 */
export function loginRowText(input: LoginRowInput): LoginRowText | null {
  const { note, session, needButton, dailyAggregate, busy, message } = input;
  if (note) return { text: note, warn: true };
  if (busy && message) return { text: message, warn: false };
  if (session?.tone === "warn") return { text: session.text, warn: true };
  if (dailyAggregate && needButton) {
    return { text: "当前为官方每日合计；登录网页后可查看按对话明细", warn: false };
  }
  if (session) return { text: session.text, warn: false };
  if (message) return { text: message, warn: false };
  return null;
}
