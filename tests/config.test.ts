import { expect, test } from "bun:test";
import { applyLightweightPreset } from "../src/config";
import type { AppConfig } from "../src/config";

test("lightweight preset keeps saved weather location and preference", () => {
  const current: AppConfig = {
    features: { media: true, tray: true, sharing: true, notifications: true, activity: true },
    widgets: ["quicksettings", "sysmon", "calendar", "pomodoro", "lyric", "weather"],
    weatherLocation: { name: "Jakarta, Indonesia", latitude: -6.2, longitude: 106.8 },
    weatherFollowWindows: false,
  };

  const next = applyLightweightPreset(current);

  expect(next.features).toEqual({
    media: false,
    tray: true,
    sharing: false,
    notifications: false,
    activity: false,
  });
  expect(next.widgets).toEqual(["quicksettings", "calendar"]);
  expect(next.weatherLocation).toEqual(current.weatherLocation);
  expect(next.weatherFollowWindows).toBe(false);
});
