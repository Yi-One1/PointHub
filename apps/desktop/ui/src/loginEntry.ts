/**
 * 登录窗口开在哪：导入入口的文案与按钮都按这一个判断走。
 *
 * 三个取值对应三件事实，不按平台写分支：
 * - `system-browser`：平台有 OAuth 授权页，在系统浏览器里授权换令牌；
 * - `in-app-auth`：同样走官方授权，但窗口开在应用内，一次登录连网页会话一起拿；
 * - `in-app-web`：平台没有 OAuth，只能在应用内登录网页，拿到的只是网页会话。
 *
 * 以前这段判断散在 App.tsx 里（`vendor === "doubao-work"` 之类），
 * 每加一个平台就要改界面。集中在这里，界面只认「窗口开在哪」。
 */
export type LoginHost = "system-browser" | "in-app-auth" | "in-app-web";

/** 登录步骤里称呼平台用的短名（平台全称带「CN」，步骤文案里不写）。 */
export function loginName(vendor: string): string {
  if (vendor === "trae-cn") return "Trae";
  if (vendor === "qoder-cn") return "Qoder";
  if (vendor === "huawei-codedao") return "华为云码道";
  if (vendor === "workbuddy") return "WorkBuddy";
  return "";
}

export function loginHost(vendor: string): LoginHost {
  // 豆包工作没有 OAuth 授权页：登录网页、拿网页会话，签到仍要客户端点。
  if (vendor === "doubao-work") return "in-app-web";
  // 其余平台的应用内授权：窗口里完成授权，令牌与需要的网页会话一起落库。
  if (
    vendor === "trae-cn" ||
    vendor === "qoder-cn" ||
    vendor === "huawei-codedao" ||
    vendor === "workbuddy"
  ) {
    return "in-app-auth";
  }
  return "system-browser";
}
