import {
  DEFAULT_LOCALE,
  LOCALE_STORAGE_KEY,
  normalizeAppLocale,
  persistLocaleOutcome,
  readStoredLocale,
  type AppLocale,
} from "../i18n/locale";
import { changeAppLocale } from "./i18n";
import {
  AUTOMATIC_TIME_ZONE,
  browserTimeZone,
  getStorage,
  isValidTimeZone,
  resolveInitialTimeZone,
  TIME_ZONE_STORAGE_KEY,
  type TimeZonePreference,
} from "./time-zone";

export interface PreferencesSnapshot {
  locale: AppLocale;
  timeZone: TimeZonePreference;
  effectiveTimeZone: string;
}

export interface TimeZoneSelectionResult {
  /** The selection passed validation and is now the applied preference. */
  applied: boolean;
  /** The browser stored the selection; false for a denied or unavailable store. */
  stored: boolean;
}

let locale: AppLocale = readStoredLocale() ?? DEFAULT_LOCALE;
let timeZone: TimeZonePreference = resolveInitialTimeZone();

let snapshot: PreferencesSnapshot = buildSnapshot();
const listeners = new Set<() => void>();

function buildSnapshot(): PreferencesSnapshot {
  return {
    locale,
    timeZone,
    effectiveTimeZone: timeZone === AUTOMATIC_TIME_ZONE ? browserTimeZone : timeZone,
  };
}

function emit() {
  snapshot = buildSnapshot();
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot(): PreferencesSnapshot {
  return snapshot;
}

/** Apply a language immediately and report whether the browser stored it. */
export function setLocale(value: AppLocale): boolean {
  locale = normalizeAppLocale(value) ?? DEFAULT_LOCALE;
  const stored = persistLocaleOutcome(locale);
  changeAppLocale(locale);
  emit();
  return stored;
}

/**
 * Apply a validated time zone selection in memory and persist it, reporting
 * both parts separately.
 */
export function applyTimeZoneSelection(value: string): TimeZoneSelectionResult {
  if (value !== AUTOMATIC_TIME_ZONE && !isValidTimeZone(value)) {
    return { applied: false, stored: false };
  }

  timeZone = value;
  const stored = persistTimeZone(value);
  emit();
  return { applied: true, stored };
}

export function setTimeZone(value: string): boolean {
  return applyTimeZoneSelection(value).applied;
}

function persistTimeZone(preference: string): boolean {
  const storage = getStorage();
  if (!storage) {
    return false;
  }

  try {
    storage.setItem(TIME_ZONE_STORAGE_KEY, preference);
    return true;
  } catch {
    // A browser that denies storage keeps the selection for this page only.
    return false;
  }
}

export const preferencesStore = {
  subscribe,
  getSnapshot,
};

/** Effective display zone for formatting outside React (defaults to the browser zone). */
export function getEffectiveTimeZone(): string {
  return snapshot.effectiveTimeZone;
}
