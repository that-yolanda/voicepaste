import { strict as assert } from "node:assert"
import { test } from "node:test"
import { summarizeLanguages } from "../lib/model-languages"

test("shows short language lists in full and in their own order", () => {
  assert.deepEqual(summarizeLanguages(["zh", "en", "ja", "ko", "yue"]), {
    shown: ["zh", "en", "ja", "ko", "yue"],
    hiddenCount: 0,
  })
})

test("collapses long lists to popular languages first", () => {
  const codes = ["zh", "en", "ja", "yue", "wuu", "nan", "hak"]
  assert.deepEqual(summarizeLanguages(codes), {
    shown: ["zh", "yue", "en", "ja"],
    hiddenCount: 3,
  })
})

test("fills the summary with the model's order when few popular languages match", () => {
  const codes = ["fr", "de", "es", "it", "pt", "en"]
  assert.deepEqual(summarizeLanguages(codes), {
    shown: ["en", "fr", "de", "es"],
    hiddenCount: 2,
  })
})
