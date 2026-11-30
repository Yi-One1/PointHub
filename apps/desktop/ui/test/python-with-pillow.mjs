/**
 * 找一个带 Pillow 的 Python 解释器。
 *
 * 为什么需要这一层：图标校验要调 scripts/gen-app-icons.py 读像素，而机器上可能装了
 * 多个 Python——`python` 有时指向没有 Pillow 的那个（例如随工具链附带的最小环境），
 * 直接写死 `python` 会让三条断言以 ModuleNotFoundError 变红，看起来像代码回归。
 *
 * 顺序：POINTHUB_PYTHON 环境变量 → python → python3 → py -3。
 * 都探测不到就返回 null，由调用方 skip 并打印原因，不静默通过。
 */
import { spawnSync } from "node:child_process";

const PROBE = "import PIL, sys; sys.stdout.write(PIL.__version__)";

let cached;

/** @returns {{ cmd: string, prefix: string[], version: string } | null} */
export function findPythonWithPillow() {
  if (cached !== undefined) return cached;

  const candidates = [];
  if (process.env.POINTHUB_PYTHON) candidates.push([process.env.POINTHUB_PYTHON, []]);
  candidates.push(["python", []], ["python3", []], ["py", ["-3"]]);

  for (const [cmd, prefix] of candidates) {
    const r = spawnSync(cmd, [...prefix, "-c", PROBE], { encoding: "utf8" });
    if (r.error) continue; // 命令不存在
    if (r.status === 0) {
      cached = { cmd, prefix, version: r.stdout.trim() };
      return cached;
    }
  }

  cached = null;
  return cached;
}

export const NO_PYTHON_REASON =
  "本机没有带 Pillow 的 Python，跳过像素校验（pip install pillow，或用 POINTHUB_PYTHON 指定解释器）";
