/**
 * 图标资产清单。
 *
 * 只做「路径 → URL」的集中登记，方便测试统一校验：
 * - 品牌图标来自用户提供的完整彩色图标，自带浅色圆角底；
 * - 积分图标四种色调，按位置语义选用（见 styles.css 的 .pts-*）；
 * - 平台 logo 统一 256×256 透明 PNG，来自各平台矢量源或大尺寸原图；
 *   未知平台由调用方回退成识别色圆点。
 */
import brandIcon from "./assets/brand/pointhub-icon.svg";
import brandMarkDark from "./assets/brand/pointhub-mark-dark.svg";
import brandMark from "./assets/brand/pointhub-mark.svg";
import pointsBronze from "./assets/points/points-bronze.png";
import pointsInk from "./assets/points/points-ink.png";
import pointsJade from "./assets/points/points-jade.png";
import pointsRuby from "./assets/points/points-ruby.png";
import vendorHuaweiCodeArts from "./assets/vendors/huawei-codedao.png";
import vendorDoubaoWork from "./assets/vendors/doubao-work.png";
import vendorQoder from "./assets/vendors/qoder.png";
import vendorTrae from "./assets/vendors/trae.png";
import vendorWorkBuddy from "./assets/vendors/workbuddy.png";

/** 完整彩色应用图标：侧栏品牌位、启动页。 */
export const BRAND_ICON = brandIcon;
/** 透明底的品牌标记：侧栏、启动页、托盘等小尺寸场景。 */
export const BRAND_MARK = brandMark;
/** 深色底专用的标记：绿色提亮，留给深色主题与深色托盘。 */
export const BRAND_MARK_DARK = brandMarkDark;

export type PointsTone = "bronze" | "ink" | "jade" | "ruby";

/** 积分单位图标。 */
export const POINTS_ICON: Record<PointsTone, string> = {
  bronze: pointsBronze,
  ink: pointsInk,
  jade: pointsJade,
  ruby: pointsRuby,
};

/** 平台 logo。查不到时返回 undefined，由调用方回退成 VENDOR_TONE 圆点。 */
export const VENDOR_ICON: Record<string, string> = {
  "workbuddy": vendorWorkBuddy,
  "trae-cn": vendorTrae,
  "qoder-cn": vendorQoder,
  "huawei-codedao": vendorHuaweiCodeArts,
  "doubao-work": vendorDoubaoWork,
};

/** 平台显示名：活动流水里用来区分不同平台的同名账号。 */
export const VENDOR_NAME: Record<string, string> = {
  "workbuddy": "WorkBuddy",
  "trae-cn": "Trae",
  "qoder-cn": "Qoder",
  "huawei-codedao": "华为云码道",
  "doubao-work": "豆包工作",
};
