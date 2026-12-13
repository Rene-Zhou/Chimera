/** v1 数据导入引导（首次启动或设置中再次打开）：说明将导入的内容，确认后导入并显示结果。 */
import * as Dialog from "@radix-ui/react-dialog";
import { useTranslation } from "react-i18next";
import { LoaderCircle } from "lucide-react";
import { closeV1Import, runV1Import, useV1Import } from "./v1Import";

export function V1ImportDialog() {
  const { t } = useTranslation();
  const s = useV1Import();
  return (
    <Dialog.Root open={s.open} onOpenChange={(o) => !o && closeV1Import()}>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay-wrap" style={{ zIndex: 50 }} />
        <Dialog.Content className="dialog small" aria-describedby="v1-import-desc" data-testid="v1-import">
          <Dialog.Title asChild>
            <h2>{t("v1import.title")}</h2>
          </Dialog.Title>
          {(s.phase === "ask" || s.phase === "running") && (
            <>
              <p id="v1-import-desc">{t("v1import.intro")}</p>
              <ul className="v1-list">
                <li>{t("v1import.items.library")}</li>
                <li>{t("v1import.items.bookmarks")}</li>
                <li>{t("v1import.items.positions")}</li>
                <li>{t("v1import.items.settings")}</li>
              </ul>
              <p>{t("v1import.safe")}</p>
            </>
          )}
          {s.phase === "done" && s.report && (
            <div id="v1-import-desc" role="status">
              <p>{t("v1import.done")}</p>
              <ul className="v1-list" data-testid="v1-import-report">
                <li>{t("v1import.result.books", { count: s.report.books })}</li>
                <li>{t("v1import.result.bookmarks", { count: s.report.bookmarks })}</li>
                <li>{t("v1import.result.positions", { count: s.report.positions })}</li>
                <li>{s.report.settings ? t("v1import.result.settings") : t("v1import.result.noSettings")}</li>
              </ul>
              {s.report.skipped.length > 0 && <p>{t("v1import.result.skipped", { count: s.report.skipped.length })}</p>}
            </div>
          )}
          {s.phase === "missing" && (
            <p id="v1-import-desc" role="status">
              {t("v1import.missing")}
            </p>
          )}
          {s.phase === "error" && (
            <p id="v1-import-desc" role="alert">
              {t(`v1import.error.${s.error ?? "default"}`, { defaultValue: t("v1import.error.default") })}
            </p>
          )}
          <div className="foot">
            {s.phase === "ask" || s.phase === "running" ? (
              <>
                <button className="btn" disabled={s.phase === "running"} onClick={closeV1Import}>
                  {t("v1import.later")}
                </button>
                <button className="btn primary" disabled={s.phase === "running"} onClick={() => void runV1Import()}>
                  {s.phase === "running" && <LoaderCircle className="spin" aria-hidden="true" size={14} />}
                  {s.phase === "running" ? t("v1import.running") : t("v1import.import")}
                </button>
              </>
            ) : (
              <button className="btn primary" onClick={closeV1Import}>
                {t("common.close")}
              </button>
            )}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
