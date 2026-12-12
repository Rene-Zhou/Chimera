/**
 * HHCtrl ALink/KLink 降级链接的选择列表（protocol.ts 授权规则 2）：只列出当前书索引中匹配的页面，
 * 由用户选择打开；不触发跨书打开或其他动作。
 */
import * as Dialog from "@radix-ui/react-dialog";
import { useTranslation } from "react-i18next";
import { FileText } from "lucide-react";
import { openPage } from "../state/actions";
import { useUi } from "../state/ui";
import { Icon } from "./Icon";

export function KlinkDialog() {
  const { t } = useTranslation();
  const klink = useUi((s) => s.klink);
  const close = () => useUi.getState().set({ klink: null });
  return (
    <Dialog.Root open={Boolean(klink)} onOpenChange={(o) => !o && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay-wrap" style={{ zIndex: 50 }} />
        <Dialog.Content className="dialog small" aria-describedby={undefined}>
          <Dialog.Title asChild>
            <h2>{t(klink?.type === "alink" ? "klink.titleAlink" : "klink.title")}</h2>
          </Dialog.Title>
          {klink && (
            <>
              <p>{t("klink.keywords", { keywords: klink.keywords.join("；") })}</p>
              {klink.targets.length === 0 ? (
                <p>{t("klink.none")}</p>
              ) : (
                <div className="menu" style={{ padding: 0, maxHeight: 320 }}>
                  {klink.targets.map((x) => (
                    <button
                      key={x.path + "#" + (x.fragment ?? "")}
                      className="mi"
                      style={{ height: 32 }}
                      onClick={() => {
                        void openPage(klink.tabId, { path: x.path, fragment: x.fragment });
                        close();
                      }}
                    >
                      <Icon icon={FileText} size="sm" />
                      <span className="t">{x.title}</span>
                      <span className="k">{x.path.split("/").pop()}</span>
                    </button>
                  ))}
                </div>
              )}
            </>
          )}
          <div className="foot">
            <Dialog.Close className="btn">{t("common.close")}</Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
