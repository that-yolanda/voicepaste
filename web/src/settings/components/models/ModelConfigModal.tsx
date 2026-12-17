/**
 * Right-side model configuration modelModals.
 *
 * - AsrModelConfigModal: FIELD_META-driven fields (common directly visible,
 *   advanced collapsed), matching the previous ModelCard expand panel minus
 *   credential fields (those live in the provider credential card).
 * - LlmModelConfigModal: model id / display name + inference params
 *   (reasoning, temperature / max_tokens / top_p, only user-set values are
 *   sent).
 *
 * Header: remove; footer: test, reset and model selection.
 */

import { ChevronsUp, Info, LoaderCircle, RotateCcw, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/settings/components/Button";
import { Collapse } from "@/settings/components/Collapse";
import { DefaultAction } from "@/settings/components/DefaultAction";
import { Input } from "@/settings/components/Input";
import { Modal } from "@/settings/components/Modal";
import { renderControl } from "@/settings/components/models/FieldControl";
import {
  DETECTION_TIMEOUT_MS,
  type ModelTestTarget,
  useModelTest,
} from "@/settings/components/models/ModelTest";
import { SegmentedControl } from "@/settings/components/SegmentedControl";
import { SectionItem, SectionItemList } from "@/settings/layout/PageLayout";
import { DOUBAO_LANGUAGE_CODES, languageName } from "@/settings/lib/languages";
import {
  type AsrDefaults,
  getFieldMeta,
  getMergedAsrConfig,
  isModelFieldVisible,
  type MergedField,
  resolveFieldMeta,
} from "@/settings/lib/model";
import { isCredentialRevision, withReasoningEffort } from "@/settings/lib/providers";
import {
  type AutoReasoningStep,
  type CatalogReasoningResult,
  isAutoReasoningStep,
  isReasoningEffort,
  type LlmModelEntry,
  type LlmModelParams,
  parseReasoningEffort,
  REASONING_EFFORTS,
  type ReasoningStepContext,
  type RegistryModel,
} from "@/settings/types/models";

/** Build a nested patch from a flattened key (e.g. "corpus.x" → { corpus: { x } }). */
function patchFromFlatKey(flatKey: string, value: unknown): Record<string, unknown> {
  const idx = flatKey.indexOf(".");
  if (idx === -1) return { [flatKey]: value };
  const parent = flatKey.slice(0, idx);
  const child = flatKey.slice(idx + 1);
  return { [parent]: { [child]: value } };
}

export function ModelAddActions({
  onAdd,
  disabled,
  busy,
}: {
  onAdd: (useModel: boolean) => void;
  disabled: boolean;
  /** Progress shown in place of "add and use" while the model is being added. */
  busy?: string;
}) {
  const { t } = useTranslation();
  return (
    <div className="ml-auto flex flex-wrap justify-end gap-2">
      <Button disabled={disabled} onClick={() => onAdd(false)}>
        {t("ui.models.add_model")}
      </Button>
      <Button variant="accent" disabled={disabled} onClick={() => onAdd(true)}>
        {busy ? <LoaderCircle size={14} className="animate-spin" /> : null}
        {busy ?? t("ui.models.add_and_use_model")}
      </Button>
    </div>
  );
}

/* ======================================================================
   ASR modelModal
   ====================================================================== */

interface AsrModelConfigModalProps {
  model: RegistryModel;
  onClose: () => void;
  userConfig: Record<string, unknown> | undefined;
  asrDefaults: AsrDefaults | null;
  onConfigChange: (modelId: string, patch: Record<string, unknown>) => void;
  onReset: (modelId: string) => void;
  /** Upstream model slug of a user-defined model (OpenRouter). */
  requestModel?: string;
  onRequestModelChange?: (value: string) => void;
  /** Preset removal (positive list) or file deletion for local models. */
  onRemove: (model: RegistryModel) => void;
  removeLabel: string;
  isCurrent?: boolean;
  onSetDefault?: () => void;
  defaultDisabled?: boolean;
  testTarget?: ModelTestTarget;
}

export function AsrModelConfigModal({
  model,
  onClose,
  userConfig,
  asrDefaults,
  onConfigChange,
  onReset,
  requestModel,
  onRequestModelChange,
  onRemove,
  removeLabel,
  isCurrent,
  onSetDefault,
  defaultDisabled,
  testTarget,
}: AsrModelConfigModalProps) {
  const { t, i18n } = useTranslation();
  const test = useModelTest(testTarget);
  const [advancedExpanded, setAdvancedExpanded] = useState(false);
  // Bumped to drop a cleared request model: a model that defines itself must
  // name the slug it asks for.
  const [requestField, setRequestField] = useState(0);
  const isVad = model.category === "vad";

  const fields = useMemo(() => {
    if (isVad) {
      return Object.entries(asrDefaults?.vad ?? model.default_config ?? {}).map(([key, value]) => ({
        key: `vad.${key}`,
        value,
      }));
    }
    return getMergedAsrConfig(model, userConfig, asrDefaults);
  }, [model, userConfig, asrDefaults, isVad]);
  const fieldMeta = (f: MergedField) => getFieldMeta(f.key, f.value, model);
  const effectiveConfig = Object.fromEntries(fields.map((f) => [f.key, f.value]));

  const visible = fields.filter((f) => {
    const meta = fieldMeta(f);
    if (meta.group === "credentials" || meta.group === "advanced") return false;
    return isModelFieldVisible(model, f.key, effectiveConfig);
  });
  const advanced = fields.filter(
    (f) => fieldMeta(f).group === "advanced" && isModelFieldVisible(model, f.key, effectiveConfig),
  );
  // VAD model rows surface the shared VAD params (they write asr_defaults.vad).
  const vadFields = isVad
    ? fields.filter((f) => f.key.startsWith("vad.") && fieldMeta(f).group !== "credentials")
    : [];
  const shown = isVad ? vadFields : visible;

  const requestModelField =
    model.engine === "openrouter" && onRequestModelChange ? (
      <SectionItem
        title={t("ui.models.model_id")}
        action={
          <Input
            key={`request-model-${requestField}`}
            aria-label={t("ui.models.model_id")}
            className="w-full"
            value={requestModel ?? ""}
            placeholder={t("ui.models.model_id_placeholder")}
            onChange={(value) => {
              if (value.trim()) onRequestModelChange(value.trim());
              else setRequestField((count) => count + 1);
            }}
            commitOnBlur
          />
        }
      />
    ) : null;

  const renderField = (field: MergedField) => {
    const meta = resolveFieldMeta(fieldMeta(field), t);
    if (model.engine === "volcengine" && field.key === "language") {
      meta.options = [
        { value: "", label: t("field.doubao.language.default") },
        ...Object.entries(DOUBAO_LANGUAGE_CODES).map(([code, value]) => ({
          value,
          label: languageName(code, i18n.language),
        })),
      ];
    }
    if (model.engine === "volcengine" && field.key === "resource_id") {
      meta.options = meta.options?.map((option) => ({
        ...option,
        label: `${option.label} (${option.value})`,
      }));
    }
    const control = renderControl(meta, field.value, (value) =>
      onConfigChange(model.id, patchFromFlatKey(field.key, value)),
    );
    const fullWidth = field.key === "transcript_edit";
    return (
      <SectionItem
        key={field.key}
        title={meta.label}
        tooltip={
          [meta.description, meta.tooltip].filter(Boolean).length > 0 ? (
            <div className="space-y-1">
              {meta.description && <p>{meta.description}</p>}
              {meta.tooltip && <p>{meta.tooltip}</p>}
            </div>
          ) : undefined
        }
        action={fullWidth ? undefined : control}
      >
        {fullWidth ? control : undefined}
      </SectionItem>
    );
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={t("ui.models.model_config")}
      headerAction={
        <Button
          variant="ghost"
          size="icon"
          title={removeLabel}
          disabled={test.testing}
          onClick={() => onRemove(model)}
        >
          <Trash2 size={15} />
        </Button>
      }
      footer={
        <>
          {test.button}
          <Button variant="ghost" disabled={test.testing} onClick={() => onReset(model.id)}>
            <RotateCcw size={15} />
            {t("ui.model.reset")}
          </Button>
          {onSetDefault && (
            <div className="ml-auto">
              <DefaultAction
                current={isCurrent}
                onSelect={onSetDefault}
                disabled={defaultDisabled || test.testing}
                label={t("ui.models.use_model")}
                variant="accent"
              />
            </div>
          )}
        </>
      }
    >
      {requestModelField || shown.length > 0 ? (
        <SectionItemList>
          {requestModelField}
          {shown.map(renderField)}
        </SectionItemList>
      ) : (
        <p className="text-sm text-text-muted">{t("ui.models.no_config_fields")}</p>
      )}
      {!isVad && advanced.length > 0 && (
        <div className="mt-2 space-y-2">
          <Collapse open={advancedExpanded}>
            <SectionItemList>{advanced.map(renderField)}</SectionItemList>
          </Collapse>
          <Button variant="ghost" className="w-full" onClick={() => setAdvancedExpanded((v) => !v)}>
            <ChevronsUp
              size={15}
              className={`transition-transform duration-300 ${advancedExpanded ? "rotate-0" : "rotate-180"}`}
            />
            {t("ui.model.more_params")}
          </Button>
        </div>
      )}
    </Modal>
  );
}

/* ======================================================================
   LLM modelModal
   ====================================================================== */

type ParamKey = "temperature" | "max_tokens" | "top_p";

const PARAM_FIELDS: {
  key: ParamKey;
  label: string;
  min: number;
  max: number;
  step: number;
  placeholder: string;
}[] = [
  {
    key: "temperature",
    label: "ui.models.param_temperature",
    min: 0,
    max: 2,
    step: 0.1,
    placeholder: "0.3",
  },
  {
    key: "max_tokens",
    label: "ui.models.param_max_tokens",
    min: 1,
    max: 32768,
    step: 1,
    placeholder: "8000",
  },
  { key: "top_p", label: "ui.models.param_top_p", min: 0, max: 1, step: 0.05, placeholder: "—" },
];

/**
 * Providers whose interface has no tiers. A manual tier other than "none"
 * goes out as "on" there, or as no reasoning parameter at all.
 */
const TIERLESS_PROVIDERS: Record<string, "switch_only" | "off_only"> = {
  siliconflow: "switch_only",
  anthropic: "off_only",
};

/**
 * Parameters a provider's interface cannot take, so the dialog does not offer
 * them: current Claude models refuse both. The backend leaves them out of the
 * request whatever the entry says.
 */
const REFUSED_PARAMS: Record<string, ParamKey[]> = {
  anthropic: ["temperature", "top_p"],
};

/** What `work` resolves to, or undefined when it has not resolved by `deadline`. */
async function byDeadline<T>(work: Promise<T>, deadline: number): Promise<T | undefined> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      work,
      new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), Math.max(0, deadline - Date.now()));
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

interface LlmModelConfigModalProps {
  /** The provider the model is configured under: its interface decides what a tier can mean. */
  providerId: string;
  /** Current entry values (id / name / request_model override / params). */
  entry: LlmModelEntry;
  /** Registry preset display name, when this entry references one. */
  presetName?: string;
  /** Request string used when no override is set (preset default or id). */
  requestDefault: string;
  isCustom: boolean;
  showReasoning: boolean;
  /** Step the automatic mode starts from, when one is recorded for the model. */
  autoReasoningStep?: AutoReasoningStep;
  /**
   * Judges the automatic step from the provider's model catalog, without a
   * request. Resolves to undefined when the catalog says nothing about the
   * model, which leaves the question to a detection request.
   */
  catalogStep?: (requestId: string) => Promise<CatalogReasoningResult | undefined>;
  isNew?: boolean;
  /** A new entry whose request string is already used by another model. */
  duplicate?: boolean;
  /**
   * Find the automatic reasoning step as soon as the dialog opens: for a model
   * that was just added without one.
   */
  detectOnOpen?: boolean;
  saving?: boolean;
  onClose: () => void;
  /** Saves the entry. For a saved model it resolves to whether the save went through. */
  onChange: (entry: LlmModelEntry) => unknown;
  onRemove?: () => void;
  /**
   * Adds the entry as it stands, once its automatic reasoning step is settled,
   * then records that step for it. `step` is undefined for "off"; `context`
   * names the request or catalog lookup that settled it.
   */
  onAdd?: (
    entry: LlmModelEntry,
    useModel: boolean,
    step?: AutoReasoningStep,
    context?: ReasoningStepContext,
  ) => unknown;
  /**
   * Has the backend record the automatic step a detection settled on for this
   * saved model, which asks for `modelId` as stored; `undefined` clears it.
   * Only the backend records steps.
   */
  onRecordStep?: (
    modelId: string | undefined,
    step: AutoReasoningStep | undefined,
    context: ReasoningStepContext,
  ) => Promise<void>;
  /** The context of one request, read when that request begins. */
  getRecordContext?: (expected?: AutoReasoningStep) => ReasoningStepContext;
  /** Clear the saved request model and parameters instead of patching them. */
  onReset?: () => unknown;
  onModelIdHelp?: () => void;
  isCurrent?: boolean;
  onSetDefault?: () => void;
  testTarget?: ModelTestTarget;
  showToast: (message: string, tone: "success" | "error") => void;
}

export function LlmModelConfigModal({
  providerId,
  entry,
  presetName,
  requestDefault,
  isCustom,
  showReasoning,
  autoReasoningStep,
  catalogStep,
  isNew = false,
  duplicate = false,
  detectOnOpen = false,
  saving = false,
  onClose,
  onChange,
  onRemove,
  onAdd,
  onRecordStep,
  getRecordContext,
  onReset,
  onModelIdHelp,
  isCurrent,
  onSetDefault,
  testTarget,
  showToast,
}: LlmModelConfigModalProps) {
  const { t } = useTranslation();
  // Requests resolve after re-renders: what follows them must read the entry
  // as it is by then, not the one from the render that sent the request.
  const latest = useRef({ entry, onChange, autoReasoningStep, getRecordContext });
  latest.current.entry = entry;
  latest.current.onChange = onChange;
  latest.current.autoReasoningStep = autoReasoningStep;
  latest.current.getRecordContext = getRecordContext;
  const [detecting, setDetecting] = useState(false);
  // True from the moment "add" starts settling the reasoning step until the
  // entry is handed over. The dialog must not close in between, and the form
  // is locked: what gets added is what was on screen when "add" was clicked.
  const [adding, setAdding] = useState(false);
  const addStarted = useRef(false);
  // Bumped to drop a tier that was typed but is not one of the seven: the
  // field then shows the saved tier again.
  const [tierField, setTierField] = useState(0);
  // A detection outlives the render that started it. What follows it must not
  // land on a dialog that has closed.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  /** The model the entry asks the provider for. */
  const requestsModel = (value: LlmModelEntry) =>
    isNew ? value.id.trim() : value.request_model?.trim() || requestDefault;

  /** Whether a detection started for `model` still speaks for the entry as it stands. */
  const detectionIsCurrent = (model: string) =>
    mounted.current && requestsModel(latest.current.entry) === model;

  /** The context of one request as it starts; never shared between requests. */
  const requestContextFor = (expected: AutoReasoningStep | undefined) => {
    const context = latest.current.getRecordContext?.(expected);
    if (!context) return undefined;
    return { ...context, expected: expected ?? context.expected };
  };

  /**
   * Have the backend record the step a detection settled on, so the next
   * request starts there. "off", and anything unknown, clears the record.
   * A result without the identity of its own request is not sent.
   */
  const recordAutoStep = async (step: string, context?: ReasoningStepContext) => {
    const current = latest.current.entry;
    // A model still being added is not saved yet: `add` hands its step over.
    // In manual mode the tier is the user's, and a gateway of unknown dialect
    // has no reasoning setting at all.
    if (!mounted.current || isNew || !showReasoning || current.params?.reasoning_effort) return;
    if (!context?.baseUrl?.trim() || context.revision === undefined) return;
    if (context.fromCatalog && !isCredentialRevision(context.credentialRevision)) return;
    await onRecordStep?.(
      current.request_model,
      isAutoReasoningStep(step) ? step : undefined,
      context,
    );
  };
  const test = useModelTest(testTarget, recordAutoStep, () =>
    requestContextFor(latest.current.autoReasoningStep),
  );

  const tierless = TIERLESS_PROVIDERS[providerId];
  const paramFields = PARAM_FIELDS.filter(
    (field) => !REFUSED_PARAMS[providerId]?.includes(field.key),
  );
  const manualTier = entry.params?.reasoning_effort;
  // Automatic mode names what the next request asks for: the recorded step,
  // else the step a request has just settled on, else "off", where the
  // backend's chain always starts.
  const autoStep = autoReasoningStep ?? test.settledStep;
  const shownStep = manualTier ?? autoStep ?? "none";

  const setParams = (key: (typeof PARAM_FIELDS)[number]["key"], raw: string) => {
    const trimmed = raw.trim();
    const next: LlmModelParams = { ...entry.params };
    if (!trimmed) delete next[key];
    else {
      const n = Number(trimmed);
      const field = PARAM_FIELDS.find((f) => f.key === key);
      if (!field || !Number.isFinite(n) || n < field.min || n > field.max) return;
      next[key] = n;
    }
    onChange({ ...entry, params: Object.keys(next).length > 0 ? next : undefined });
  };

  const setMode = (mode: "auto" | "manual") => {
    // Manual without a tier of its own starts from the lowest one.
    const tier = isReasoningEffort(shownStep) ? shownStep : "low";
    onChange({
      ...entry,
      params: withReasoningEffort(entry.params, mode === "auto" ? undefined : tier),
    });
  };

  const commitTier = (text: string) => {
    const tier = parseReasoningEffort(text);
    if (!tier) {
      setTierField((value) => value + 1);
      showToast(t("ui.models.reasoning_invalid", { tiers: REASONING_EFFORTS.join(", ") }), "error");
      return;
    }
    if (tier === manualTier) {
      // Only the spelling differs ("Low "): show the tier as it is stored.
      if (text !== tier) setTierField((value) => value + 1);
      return;
    }
    onChange({ ...entry, params: withReasoningEffort(entry.params, tier) });
  };

  /**
   * Settle the automatic step: the catalog decides when it can, else a
   * detection request. Both share one budget, so that a slow catalog never
   * holds up adding a model for long.
   */
  const detectAutoStep = async (
    requestId: string,
  ): Promise<{ step?: string; context?: ReasoningStepContext } | undefined> => {
    const deadline = Date.now() + DETECTION_TIMEOUT_MS;
    const baseCatalogContext = requestContextFor(latest.current.autoReasoningStep);
    const fromCatalog = await byDeadline(
      catalogStep?.(requestId) ?? Promise.resolve(undefined),
      deadline,
    );
    // The lookup gave the entry time to ask for another model, or the dialog to close.
    if (!detectionIsCurrent(requestId)) return undefined;
    if (fromCatalog) {
      const catalogContext: ReasoningStepContext | undefined = baseCatalogContext
        ? {
            ...baseCatalogContext,
            fromCatalog: true,
            credentialRevision: fromCatalog.credentialRevision,
          }
        : undefined;
      void recordAutoStep(fromCatalog.step, catalogContext);
      return { step: fromCatalog.step, context: catalogContext };
    }
    setDetecting(true);
    try {
      return await test.probe(deadline - Date.now());
    } finally {
      setDetecting(false);
    }
  };
  /** The latest `detectAutoStep`, for the effect below that runs once. */
  const detectRef = useRef<
    | ((
        requestId: string,
      ) => Promise<{ step?: string; context?: ReasoningStepContext } | undefined>)
    | null
  >(null);
  detectRef.current = detectAutoStep;

  // The model the entry requests: its own override, else the preset's default.
  const requestId = entry.request_model?.trim() || requestDefault;
  const detectedOnOpen = useRef(false);
  useEffect(() => {
    // A model added straight from the provider's list has no step yet. Once per
    // dialog: a later edit of the model ID runs its own detection.
    if (!detectOnOpen || detectedOnOpen.current) return;
    detectedOnOpen.current = true;
    if (showReasoning && !latest.current.entry.params?.reasoning_effort) {
      void detectRef.current?.(requestId);
    }
  }, [detectOnOpen, requestId, showReasoning]);

  const changeModelId = (value: string) => {
    if (isNew) {
      onChange({ ...entry, id: value });
      return;
    }
    const next = { ...entry, request_model: value.trim() || undefined };
    // The entry that was just submitted, before the save brings it back.
    latest.current.entry = next;
    // The recorded step was found for the model requested before. Once the
    // new request string is saved, the backend drops it: replace it.
    void (async () => {
      if (!(await onChange(next))) return;
      if (showReasoning && !latest.current.entry.params?.reasoning_effort) {
        await detectAutoStep(next.request_model?.trim() || requestDefault);
      }
    })();
  };

  const add = async (useModel: boolean) => {
    if (!onAdd || addStarted.current) return;
    const id = entry.id.trim();
    const name = entry.name?.trim();
    if (!id || !name) return;
    if (duplicate) {
      showToast(t("ui.models.duplicate_model"), "error");
      return;
    }
    addStarted.current = true;
    setAdding(true);
    try {
      const added: LlmModelEntry = { ...entry, id, name };
      // A manual tier is sent as chosen and needs no step.
      const settled =
        showReasoning && !entry.params?.reasoning_effort ? await detectAutoStep(id) : undefined;
      await onAdd(
        added,
        useModel,
        isAutoReasoningStep(settled?.step) ? settled.step : undefined,
        settled?.context,
      );
    } finally {
      addStarted.current = false;
      setAdding(false);
    }
  };

  return (
    <Modal
      open
      onClose={() => {
        if (!saving && !adding) onClose();
      }}
      title={t(isNew ? "ui.models.add_model_custom" : "ui.models.model_config")}
      headerAction={
        onRemove && (
          <Button
            variant="ghost"
            size="icon"
            title={t("ui.models.remove_model")}
            disabled={test.testing}
            onClick={onRemove}
          >
            <Trash2 size={15} />
          </Button>
        )
      }
      footer={
        <>
          {test.button}
          {!isNew && (
            <Button
              variant="ghost"
              disabled={test.testing}
              onClick={() =>
                onReset
                  ? onReset()
                  : onChange({ ...entry, request_model: undefined, params: undefined })
              }
            >
              <RotateCcw size={15} />
              {t("ui.model.reset")}
            </Button>
          )}
          {isNew && onAdd && (
            <ModelAddActions
              onAdd={(useModel) => void add(useModel)}
              disabled={saving || adding || test.testing || !entry.id.trim() || !entry.name?.trim()}
              busy={detecting ? t("ui.models.reasoning_detecting") : undefined}
            />
          )}
          {!isNew && onSetDefault && (
            <div className="ml-auto">
              <DefaultAction
                current={isCurrent}
                onSelect={onSetDefault}
                disabled={saving || test.testing}
                label={t("ui.models.use_model")}
                variant="accent"
              />
            </div>
          )}
        </>
      }
    >
      <SectionItemList>
        <SectionItem
          title={t("ui.models.model_name")}
          action={
            isCustom ? (
              <Input
                aria-label={t("ui.models.model_name")}
                className="w-full"
                value={entry.name ?? ""}
                placeholder={isNew ? t("ui.models.model_name_placeholder") : entry.id}
                disabled={adding}
                onChange={(v) => onChange({ ...entry, name: isNew ? v : v.trim() || undefined })}
                commitOnBlur={!isNew}
              />
            ) : (
              <span className="text-sm text-text">{presetName ?? entry.id}</span>
            )
          }
        />
        <SectionItem
          title={t("ui.models.model_id")}
          titleAction={
            !isNew && onModelIdHelp ? (
              <button
                type="button"
                aria-label={t("ui.settings.tooltip_help", { title: t("ui.models.model_id") })}
                className="grid size-6 shrink-0 place-items-center rounded-md text-text-muted hover:bg-fill-hover hover:text-text"
                onClick={onModelIdHelp}
              >
                <Info size={13} />
              </button>
            ) : undefined
          }
          action={
            <Input
              aria-label={t("ui.models.model_id")}
              className="w-full"
              value={isNew ? entry.id : (entry.request_model ?? "")}
              placeholder={isNew ? t("ui.models.model_id_placeholder") : requestDefault}
              disabled={adding}
              onChange={changeModelId}
              commitOnBlur={!isNew}
            />
          }
        />
        {showReasoning && (
          <SectionItem
            title={t("ui.models.param_reasoning")}
            // What may be typed is said here rather than in a placeholder: in
            // manual mode the field always holds a tier, so one would never
            // be seen.
            tooltip={
              <>
                {t("ui.models.param_reasoning.tooltip")}
                {tierless && `\n${t(`ui.models.param_reasoning.tooltip_${tierless}`)}`}
              </>
            }
            action={
              <div className="flex items-center gap-3">
                <SegmentedControl
                  label={t("ui.models.param_reasoning")}
                  options={[
                    { value: "auto", label: t("ui.models.reasoning_mode_auto"), disabled: adding },
                    {
                      value: "manual",
                      label: t("ui.models.reasoning_mode_manual"),
                      disabled: adding,
                    },
                  ]}
                  value={manualTier ? "manual" : "auto"}
                  onChange={(mode) => setMode(mode as "auto" | "manual")}
                />
                {manualTier ? (
                  <Input
                    key={`manual-${tierField}`}
                    aria-label={t("ui.models.param_reasoning")}
                    className="w-28 shrink-0"
                    value={manualTier}
                    disabled={adding}
                    onChange={commitTier}
                    commitOnBlur
                  />
                ) : (
                  // The step the next request starts from; not something to type over.
                  <input
                    aria-label={t("ui.models.param_reasoning")}
                    className="h-8 w-28 shrink-0 rounded-md border border-border bg-input-bg px-3 text-sm text-text-muted focus:outline-none"
                    value={shownStep}
                    readOnly
                  />
                )}
              </div>
            }
          />
        )}
        {paramFields.map((field) => (
          <SectionItem
            key={field.key}
            title={t(field.label)}
            tooltip={t(`${field.label}.tooltip`)}
            action={
              <Input
                aria-label={t(field.label)}
                type="number"
                className="w-full"
                min={field.min}
                max={field.max}
                step={field.step}
                placeholder={field.placeholder}
                value={entry.params?.[field.key] ?? ""}
                disabled={adding}
                onChange={(v) => setParams(field.key, v)}
                commitOnBlur={!isNew}
              />
            }
          />
        ))}
      </SectionItemList>
    </Modal>
  );
}

export { patchFromFlatKey };
