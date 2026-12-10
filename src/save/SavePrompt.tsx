import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { Dialog } from "../shell/Dialog";
import type { Prompt } from "./useSave";

type Choice = "over" | "as";
interface Props {
  prompt: Prompt;
  choices: Record<number, Choice>;
  choose(tabId: number, choice: Choice): void;
  answer(id: string | null): void;
}

export function SavePrompt({ prompt, choices, choose, answer }: Props) {
  return (
    <Dialog snapCenter={prompt.snap} className={prompt.className} title={prompt.title} body={prompt.body} onCancel={() => answer(null)} actions={prompt.actions.map((a) => ({ label: a.label, kind: a.kind, onClick: () => answer(a.id === "cancel" ? null : a.id) }))}>
      {prompt.files && (
        <ul className="dlg-files">
          {prompt.files.map((f) => (
            <li key={f.tabId}>
              <Icon name="doc" /><span>{f.name}</span>
              {f.choosable && (
                <div className="dlg-choice" role="radiogroup" aria-label={t("save.choiceFor", { name: f.name })}>
                  {(["over", "as"] as const).map((c) => (
                    <label key={c}><input type="radio" name={`choice-${f.tabId}`} checked={(choices[f.tabId] ?? "over") === c} onChange={() => choose(f.tabId, c)} />{t(c === "over" ? "save.overwrite" : "file.saveAs")}</label>
                  ))}
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </Dialog>
  );
}
