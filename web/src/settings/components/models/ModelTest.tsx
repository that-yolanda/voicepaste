import type { TFunction } from "i18next";
import { LoaderCircle, Play } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { errText } from "@/i18n/errText";
import { cancelModelTest, testModel } from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import type { ReasoningStepContext } from "@/settings/types/models";

export interface ModelTestTarget {
  providerId: string;
  modelId: string;
  capability: "asr" | "llm";
  getConfig: () => Record<string, unknown>;
  disabled?: boolean;
  showToast: (message: string, tone: "success" | "error") => void;
}

/** How long settling the automatic step may hold up adding a model. */
export const DETECTION_TIMEOUT_MS = 10_000;

/** The success toast, naming what the accepted LLM request asked for. */
function successMessage(step: string | undefined, t: TFunction): string {
  if (!step) return t("ui.models.test_success");
  return `${t("ui.models.test_success")}${t("ui.models.test_reasoning_step", { step })}`;
}

/** Whether a request reached the provider, so that it succeeded or failed. */
type Outcome = { ok: true; step?: string; context?: ReasoningStepContext } | { ok: false };

export interface ProbeOutcome {
  step?: string;
  context?: ReasoningStepContext;
}

export function useModelTest(
  target: ModelTestTarget | undefined,
  /** Receives the reasoning step of each successful request that names one, with its request context. */
  onReasoningStep?: (step: string, context?: ReasoningStepContext) => void,
  /** Reads the context of one request as it starts, never shared between requests. */
  getRequestContext?: () => ReasoningStepContext | undefined,
) {
  const { t } = useTranslation();
  const [testing, setTesting] = useState(false);
  /** The step of the last successful request, with the entry it was sent for. */
  const [settled, setSettled] = useState<{
    signature: string;
    step: string;
    context?: ReasoningStepContext;
  } | null>(null);
  const active = useRef<{ id: string; signature: string } | null>(null);
  const signature = () =>
    JSON.stringify([target?.providerId, target?.modelId, target?.getConfig()], (key, value) => {
      // A recorded step is not read by a test, and recording one reloads the
      // config: neither it, nor a `params` it leaves empty, may cancel a
      // request that is running.
      if (!value || typeof value !== "object" || Array.isArray(value)) return value;
      const entries = Object.entries(value)
        .filter(([name]) => key !== "params" || name !== "auto_reasoning_effort")
        .sort(([a], [b]) => a.localeCompare(b));
      return key === "params" && entries.length === 0 ? undefined : Object.fromEntries(entries);
    });

  const cancel = useCallback(() => {
    const request = active.current;
    active.current = null;
    if (request) void cancelModelTest(request.id).catch(() => {});
  }, []);

  useEffect(() => () => cancel(), [cancel]);
  useEffect(() => {
    const current = signature();
    if (active.current && active.current.signature !== current) {
      cancel();
      setTesting(false);
    }
  });

  /** Send the request for the entry as it is now. Undefined when it was not sent. */
  const request = async (): Promise<Outcome | undefined> => {
    if (!target || target.disabled || active.current) return undefined;
    const sent = { id: crypto.randomUUID(), signature: signature() };
    active.current = sent;
    setTesting(true);
    const context = getRequestContext?.();
    try {
      const result = await testModel(
        target.getConfig(),
        target.providerId,
        target.modelId,
        target.capability,
        sent.id,
      );
      if (active.current !== sent) return undefined;
      if (result.reasoning_step)
        setSettled({
          signature: sent.signature,
          step: result.reasoning_step,
          context,
        });
      return { ok: true, step: result.reasoning_step ?? undefined, context };
    } catch (failure) {
      const current = active.current === sent;
      if (current) target.showToast(errText(failure), "error");
      return current ? { ok: false } : undefined;
    } finally {
      if (active.current === sent) {
        active.current = null;
        setTesting(false);
      }
    }
  };

  const run = async () => {
    const outcome = await request();
    if (!target || !outcome?.ok) return;
    target.showToast(successMessage(outcome.step, t), "success");
    if (outcome.step) onReasoningStep?.(outcome.step, outcome.context);
  };

  /**
   * Find the reasoning step the automatic mode should start from, with the
   * same requests the "测试" button sends. A result for the entry exactly as
   * it is now is reused. `budgetMs` is what is left of the time a detection may
   * take. Undefined when no request succeeded.
   */
  const probe = async (budgetMs = DETECTION_TIMEOUT_MS): Promise<ProbeOutcome | undefined> => {
    if (!target) return undefined;
    if (settled?.signature === signature()) {
      return { step: settled.step, context: settled.context };
    }
    /** The time ran out: the model goes on without its step. */
    const giveUp = (requestInFlight: boolean) => {
      // `cancel` forgets the request, so its own cleanup will not run: put
      // the button back here, or the dialog stays on "testing".
      if (requestInFlight) {
        cancel();
        setTesting(false);
      }
      target.showToast(t("ui.models.reasoning_detect_timeout"), "error");
      return undefined;
    };
    // The catalog lookup before this may have spent the whole budget. Nothing
    // was sent then, and a request of the user's own is left alone.
    if (budgetMs <= 0) return giveUp(false);
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const outcome = await Promise.race([
        request(),
        new Promise<"timeout">((resolve) => {
          timer = setTimeout(() => resolve("timeout"), budgetMs);
        }),
      ]);
      if (outcome === "timeout") return giveUp(true);
      if (!outcome?.ok) return undefined;
      if (outcome.step) {
        target.showToast(t("ui.models.reasoning_detected", { step: outcome.step }), "success");
        onReasoningStep?.(outcome.step, outcome.context);
      }
      return { step: outcome.step, context: outcome.context };
    } finally {
      clearTimeout(timer);
    }
  };

  /** The step of a request that succeeded for the entry as it is now, if any. */
  const settledStep = target && settled?.signature === signature() ? settled.step : undefined;

  return {
    testing,
    settledStep,
    probe,
    button: target ? (
      <Button
        variant="ghost"
        title={t("ui.models.test_description")}
        disabled={target.disabled || testing}
        onClick={() => void run()}
      >
        {testing ? <LoaderCircle size={15} className="animate-spin" /> : <Play size={15} />}
        {t(testing ? "ui.models.testing" : "ui.models.test")}
      </Button>
    ) : null,
  };
}
