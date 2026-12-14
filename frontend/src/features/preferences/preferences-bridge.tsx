import { useEffect } from "react";

import { usePreferences } from "@/hooks/use-preferences";

export function PreferencesBridge() {
  const { locale } = usePreferences();

  useEffect(() => {
    document.documentElement.lang = locale === "zh-CN" ? "zh-CN" : "en";
  }, [locale]);

  return null;
}
