import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/settings/components/Button";
import { Modal } from "@/settings/components/Modal";
import { Section, SectionContent, SectionHeader } from "@/settings/layout/PageLayout";

export function BuiltinLibraryModal({
  open,
  onClose,
  emptyMessage,
  entries,
}: {
  open: boolean;
  onClose: () => void;
  emptyMessage: string;
  entries: { id: string; title: string; preview: ReactNode; onAdd: () => void }[];
}) {
  const { t } = useTranslation();
  return (
    <Modal open={open} onClose={onClose} title={t("ui.library.templates")}>
      <div className="space-y-3 overscroll-y-auto">
        {entries.length === 0 ? (
          <p className="text-text-muted">{emptyMessage}</p>
        ) : (
          entries.map(({ id, title, preview, onAdd }) => (
            <Section key={id}>
              <SectionHeader
                title={title}
                action={
                  <Button
                    variant="accent"
                    onClick={() => {
                      onAdd();
                      onClose();
                    }}
                  >
                    {t("ui.library.add")}
                  </Button>
                }
              />
              <SectionContent>{preview}</SectionContent>
            </Section>
          ))
        )}
      </div>
    </Modal>
  );
}
