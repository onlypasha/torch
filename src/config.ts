import type { WidgetId } from "./nook";
import type { WeatherLocation } from "./weather";
export type AppConfig = { features: { media: boolean; tray: boolean; sharing: boolean; notifications: boolean; activity: boolean }; widgets: WidgetId[]; weatherLocation?: WeatherLocation | null; weatherFollowWindows?: boolean };
export type AppBootstrap = AppConfig & { platform?: "linux" };
export let runtimeConfig: AppConfig = { features: { media: true, tray: true, sharing: true, notifications: true, activity: true }, widgets: ["quicksettings", "sysmon", "calendar", "pomodoro", "lyric", "weather"] };
export let isLinux = false;
export function setRuntimeConfig({ platform, ...config }: AppBootstrap) {
  isLinux = platform === "linux";
  runtimeConfig = config;
}
export function applyLightweightPreset(config: AppConfig): AppConfig {
  return {
    ...config,
    features: {
      media: false,
      tray: true,
      sharing: false,
      notifications: false,
      activity: false,
    },
    widgets: ["quicksettings", "calendar"],
  };
}
