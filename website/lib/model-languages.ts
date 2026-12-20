// Languages readers look for first; a model's own order decides the rest.
const PRIORITY_LANGUAGES = ["zh", "yue", "en", "ja", "ko"]
// Lists up to this length are shown in full.
const FULL_LIST_LIMIT = 5
// Longer lists show this many languages before collapsing the rest.
const SUMMARY_SIZE = 4

export function summarizeLanguages(codes: readonly string[]) {
  if (codes.length <= FULL_LIST_LIMIT) {
    return { shown: [...codes], hiddenCount: 0 }
  }
  const prioritized = PRIORITY_LANGUAGES.filter((code) => codes.includes(code))
  const ordered = [
    ...prioritized,
    ...codes.filter((code) => !prioritized.includes(code)),
  ]
  return {
    shown: ordered.slice(0, SUMMARY_SIZE),
    hiddenCount: codes.length - SUMMARY_SIZE,
  }
}
