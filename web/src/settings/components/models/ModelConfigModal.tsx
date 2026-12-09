/**
 * Right-side model configuration modelModals.
 *
 * - AsrModelConfigModal: FIELD_META-driven fields (common directly visible,
 *   advanced collapsed), matching the previous ModelCard expand panel minus
 *   credential fields (those live in the provider credential card).
 * - LlmModelConfigModal: model id / display name + inference params
 *   (temperature / max_tokens / top_p, only user-set values are sent).
 *
 * Header: remove; footer: test, reset and model selection.
 */

import { ChevronsUp, Info, RotateCcw, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/settings/components/Button";
import { Collapse } from "@/settings/components/Collapse";
import { DefaultAction } from "@/settings/components/DefaultAction";
import { Input } from "@/settings/components/Input";
import { Modal } from "@/settings/components/Modal";
import { renderControl } from "@/settings/components/models/FieldControl";
import { type ModelTestTarget, useModelTest } from "@/settings/components/models/ModelTest";
import { SegmentedControl } from "@/settings/components/SegmentedControl";
import { Slider } from "@/settings/components/Slider";
import { SectionItem, SectionItemList } from "@/settings/layout/PageLayout";
import { DOUBAO_LANGUAGE_CODES, languageName } from "@/settings/lib/languages";
import {
  type AsrDefaults,
  DOUBAO_MODEL_ID,
  getFieldMeta,
  getMergedAsrConfig,
  isModelFieldVisible,
  type MergedField,
  resolveFieldMeta,
} from "@/settings/lib/model";
import {
  type AutoReasoningStep,
  type LlmModelEntry,
  type LlmModelParams,
  REASONING_EFFORTS,
  type ReasoningEffort,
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
}: {
  onAdd: (useModel: boolean) => void;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="ml-auto flex flex-wrap justify-end gap-2">
      <Button disabled={disabled} onClick={() => onAdd(false)}>
        {t("ui.models.add_model")}
      </Button>
      <Button variant="accent" disabled={disabled} onClick={() => onAdd(true)}>
        {t("ui.models.add_and_use_model")}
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
  const fieldMeta = (f: MergedField) => getFieldMeta(f.key, f.value, model.id);
  const effectiveConfig = Object.fromEntries(fields.map((f) => [f.key, f.value]));

  const visible = fields.filter((f) => {
    const meta = fieldMeta(f);
    if (meta.group === "credentials" || meta.group === "advanced") return false;
    return isModelFieldVisible(model.id, f.key, effectiveConfig);
  });
  const advanced = fields.filter(
    (f) =>
      fieldMeta(f).group === "advanced" && isModelFieldVisible(model.id, f.key, effectiveConfig),
  );
  // VAD model rows surface the shared VAD params (they write asr_defaults.vad).
  const vadFields = isVad
    ? fields.filter((f) => f.key.startsWith("vad.") && fieldMeta(f).group !== "credentials")
    : [];
  const shown = isVad ? vadFields : visible;

  const renderField = (field: MergedField) => {
    const meta = resolveFieldMeta(fieldMeta(field), t);
    if (model.id === DOUBAO_MODEL_ID && field.key === "language") {
      meta.options = [
        { value: "", label: t("field.doubao.language.default") },
        ...Object.entries(DOUBAO_LANGUAGE_CODES).map(([code, value]) => ({
          value,
          label: languageName(code, i18n.language),
        })),
      ];
    }
    if (model.id === DOUBAO_MODEL_ID && field.key === "resource_id") {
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
      {shown.length > 0 ? (
        <SectionItemList>{shown.map(renderField)}</SectionItemList>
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

const PARAM_FIELDS: {
  key: Exclude<keyof LlmModelParams, "reasoning_effort">;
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

interface LlmModelConfigModalProps {
  /** Current entry values (id / name / model_id override / params). */
  entry: LlmModelEntry;
  /** Registry preset display name, when this entry references one. */
  presetName?: string;
  /** Request string used when no override is set (preset default or id). */
  requestDefault: string;
  isCustom: boolean;
  showReasoning: boolean;
  /** Step the backend's automatic reasoning chain last settled on, if any. */
  autoReasoningStep?: AutoReasoningStep;
  isNew?: boolean;
  saving?: boolean;
  onClose: () => void;
  onChange: (entry: LlmModelEntry) => void;
  onRemove?: () => void;
  onAdd?: (useModel: boolean) => void;
  onModelIdHelp?: () => void;
  isCurrent?: boolean;
  onSetDefault?: () => void;
  testTarget?: ModelTestTarget;
}

export function LlmModelConfigModal({
  entry,
  presetName,
  requestDefault,
  isCustom,
  showReasoning,
  autoReasoningStep,
  isNew = false,
  saving = false,
  onClose,
  onChange,
  onRemove,
  onAdd,
  onModelIdHelp,
  isCurrent,
  onSetDefault,
  testTarget,
}: LlmModelConfigModalProps) {
  const { t } = useTranslation();
  const test = useModelTest(testTarget);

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

  const manualTier = entry.params?.reasoning_effort;
  // Automatic mode parks the thumb where the next manual choice would start:
  // at "low" while that is what is being requested, otherwise at "off".
  const sliderTier = (): ReasoningEffort =>
    manualTier ?? (autoReasoningStep === "low" ? "low" : "none");
  const setReasoning = (tier: ReasoningEffort | undefined) => {
    const next: LlmModelParams = { ...entry.params };
    if (tier) next.reasoning_effort = tier;
    else delete next.reasoning_effort;
    onChange({ ...entry, params: Object.keys(next).length > 0 ? next : undefined });
  };
  // Says what the last automatic request asked for, not what the model did.
  const autoCaption = (() => {
    switch (autoReasoningStep) {
      case "low":
        return t("ui.models.reasoning_auto_caption", {
          step: t("ui.models.reasoning_step_low"),
        });
      case "on":
        return t("ui.models.reasoning_auto_caption", {
          step: t("ui.models.reasoning_step_on"),
        });
      case "default":
        return t("ui.models.reasoning_auto_caption", {
          step: t("ui.models.reasoning_step_default"),
        });
      default:
        return t("ui.models.reasoning_mode_auto");
    }
  })();

  return (
    <Modal
      open
      onClose={onClose}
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
              onClick={() => onChange({ ...entry, model_id: undefined, params: undefined })}
            >
              <RotateCcw size={15} />
              {t("ui.model.reset")}
            </Button>
          )}
          {isNew && onAdd && (
            <ModelAddActions
              onAdd={onAdd}
              disabled={saving || test.testing || !entry.id.trim() || !entry.name?.trim()}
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
              value={isNew ? entry.id : (entry.model_id ?? "")}
              placeholder={isNew ? t("ui.models.model_id_placeholder") : requestDefault}
              onChange={(v) =>
                onChange(
                  isNew ? { ...entry, id: v } : { ...entry, model_id: v.trim() || undefined },
                )
              }
              commitOnBlur={!isNew}
            />
          }
        />
        {showReasoning && (
          <SectionItem
            title={t("ui.models.param_reasoning")}
            tooltip={t("ui.models.param_reasoning.tooltip")}
            action={
              <SegmentedControl
                label={t("ui.models.param_reasoning")}
                options={[
                  { value: "auto", label: t("ui.models.reasoning_mode_auto") },
                  { value: "manual", label: t("ui.models.reasoning_mode_manual") },
                ]}
                value={manualTier ? "manual" : "auto"}
                // Switching to manual without dragging adopts the tier under the thumb.
                onChange={(mode) => setReasoning(mode === "auto" ? undefined : sliderTier())}
              />
            }
          >
            <Slider
              aria-label={t("ui.models.param_reasoning")}
              steps={REASONING_EFFORTS.map((tier) => ({
                value: tier,
                label: t(`ui.models.reasoning_tier_${tier}`),
              }))}
              value={sliderTier()}
              // A drag in automatic mode is a manual choice: it switches the mode.
              onChange={(tier) => setReasoning(tier as ReasoningEffort)}
            />
            {!manualTier && <p className="text-xs text-text-muted">{autoCaption}</p>}
          </SectionItem>
        )}
        {PARAM_FIELDS.map((field) => (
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
