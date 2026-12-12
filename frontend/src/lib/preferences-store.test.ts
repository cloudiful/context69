import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { installMockStorage } from "../test-utils/storage";

type DenialMode = "getter" | "getItem" | "setItem";

function installDeniedStorage(mode: DenialMode) {
  const denied = () => {
    throw new DOMException("Storage denied", "SecurityError");
  };

  if (mode === "getter") {
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      get: denied,
    });
    return;
  }

  const storage = installMockStorage();
  if (mode === "getItem") {
    storage.getItem = denied;
  } else {
    storage.setItem = denied;
  }
}

describe("neutral preference stores", () => {
  beforeEach(() => {
    vi.resetModules();
    installMockStorage();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("defaults to English and the automatic time zone", async () => {
    const store = await import("./preferences-store");

    const snapshot = store.preferencesStore.getSnapshot();

    expect(snapshot.locale).toBe("en");
    expect(snapshot.timeZone).toBe("auto");
  });

  it("applies and persists a time zone change and notifies subscribers", async () => {
    const store = await import("./preferences-store");
    const listener = vi.fn();
    store.preferencesStore.subscribe(listener);

    expect(store.setTimeZone("UTC")).toBe(true);

    expect(listener).toHaveBeenCalledTimes(1);
    expect(store.preferencesStore.getSnapshot().timeZone).toBe("UTC");
    expect(store.getEffectiveTimeZone()).toBe("UTC");
    expect(window.localStorage.getItem("context69.timeZone")).toBe("UTC");
  });

  it("starts from the defaults when the storage getter throws", async () => {
    installDeniedStorage("getter");
    const store = await import("./preferences-store");

    expect(store.preferencesStore.getSnapshot().locale).toBe("en");
  });

  it("normalizes and persists a locale change through the shared catalog", async () => {
    const store = await import("./preferences-store");

    expect(store.setLocale("zh-CN")).toBe(true);

    expect(store.preferencesStore.getSnapshot().locale).toBe("zh-CN");
    expect(window.localStorage.getItem("context69.locale")).toBe("zh-CN");
    expect((await import("./i18n")).i18n.language).toBe("zh-CN");
  });

  it("applies a valid time zone and reports a denied store separately", async () => {
    const store = await import("./preferences-store");
    const applied = store.applyTimeZoneSelection("Asia/Tokyo");

    expect(applied).toEqual({ applied: true, stored: true });
    expect(store.preferencesStore.getSnapshot().timeZone).toBe("Asia/Tokyo");
    expect(store.preferencesStore.getSnapshot().effectiveTimeZone).toBe("Asia/Tokyo");
    expect(window.localStorage.getItem("context69.timeZone")).toBe("Asia/Tokyo");

    installDeniedStorage("setItem");
    expect(store.applyTimeZoneSelection("UTC")).toEqual({ applied: true, stored: false });
    expect(store.preferencesStore.getSnapshot().timeZone).toBe("UTC");
  });

  it("rejects an invalid time zone without changing the applied value", async () => {
    const store = await import("./preferences-store");

    expect(store.applyTimeZoneSelection("Mars/Olympus")).toEqual({ applied: false, stored: false });
    expect(store.preferencesStore.getSnapshot().timeZone).toBe("auto");
  });

  it("falls back to the automatic zone for an unknown stored value", async () => {
    window.localStorage.setItem("context69.timeZone", "Mars/Olympus");
    const store = await import("./preferences-store");

    expect(store.preferencesStore.getSnapshot().timeZone).toBe("auto");
  });
});
