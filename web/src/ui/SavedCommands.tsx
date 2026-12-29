import { type FormEvent, useCallback, useEffect, useState } from "react";
import { type SavedCommand, api, messageOf } from "../api";
import { useT } from "../i18n";
import { Button, Checkbox, Dialog, Field, Icon, IconButton, Problem, TextArea, useAction } from "./kit";

interface Props {
  /** Types a command in the terminal. */
  onPick: (command: SavedCommand) => void;
  onClose: () => void;
}

/** What this person types often, one press away on every device. */
export function SavedCommands({ onPick, onClose }: Props) {
  const t = useT();
  const [commands, setCommands] = useState<SavedCommand[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [editing, setEditing] = useState<SavedCommand | "new" | null>(null);
  const load = useCallback(
    () => api.commands().then(setCommands, (failure: unknown) => setFailed(messageOf(failure))),
    [],
  );
  useEffect(() => void load(), [load]);
  if (editing) {
    const done = () => {
      setEditing(null);
      void load();
    };
    return <Editor command={editing === "new" ? null : editing} onDone={done} onClose={onClose} />;
  }
  return (
    <Dialog title={t.savedCommands} onClose={onClose}>
      {commands?.length === 0 && <p className="text-sm text-soft">{t.noCommands}</p>}
      {commands && commands.length > 0 && (
        <ul className="grid grid-cols-1 gap-1">
          {commands.map((command) => (
            <li key={command.id} className="flex items-center">
              <button
                type="button"
                onClick={() => onPick(command)}
                className="flex min-h-11 min-w-0 flex-1 flex-col justify-center rounded-lg px-3 py-1.5 text-left text-sm transition-colors hover:bg-hover"
              >
                <span className="max-w-full truncate font-medium">{command.name}</span>
                <code className="max-w-full truncate text-xs text-soft">{command.text}</code>
              </button>
              <IconButton label={t.editOne(command.name)} icon="edit" onClick={() => setEditing(command)} />
            </li>
          ))}
        </ul>
      )}
      <Problem>{failed}</Problem>
      <Button disabled={!commands} onClick={() => setEditing("new")}>
        <Icon name="plus" className="size-4" /> {t.addCommand}
      </Button>
    </Dialog>
  );
}

interface EditorProps {
  command: SavedCommand | null;
  onDone: () => void;
  onClose: () => void;
}

function Editor({ command, onDone, onClose }: EditorProps) {
  const t = useT();
  const [name, setName] = useState(command?.name ?? "");
  const [text, setText] = useState(command?.text ?? "");
  const [enter, setEnter] = useState(command ? command.enter === 1 : true);
  const { busy, error, run } = useAction();
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (await run(() => api.saveCommand(command?.id ?? null, { name: name.trim(), text, enter }))) onDone();
  };
  return (
    <Dialog title={command ? t.editOne(command.name) : t.addCommand} onClose={onClose}>
      <form className="grid gap-4" onSubmit={(event) => void save(event)}>
        <Field
          label={t.name}
          value={name}
          onChange={(event) => setName(event.target.value)}
          data-first
          autoComplete="off"
          maxLength={64}
          required
        />
        <TextArea
          label={t.command}
          value={text}
          onChange={(event) => setText(event.target.value)}
          rows={3}
          autoCapitalize="none"
          autoComplete="off"
          spellCheck={false}
          maxLength={2000}
          required
        />
        <Checkbox label={t.pressEnter} checked={enter} onChange={setEnter} />
        {!enter && text.trimEnd().includes("\n") && <p className="text-sm text-warn">{t.linesMayRun}</p>}
        <p className="text-sm text-soft">{t.commandWarning}</p>
        <Problem>{error}</Problem>
        <div className="flex flex-wrap justify-end gap-2">
          {command && (
            <Button
              variant="danger"
              className="mr-auto"
              disabled={busy}
              onClick={() => void run(() => api.removeCommand(command.id)).then((gone) => gone && onDone())}
            >
              {t.remove}
            </Button>
          )}
          <Button onClick={onDone}>{t.cancel}</Button>
          <Button type="submit" variant="primary" disabled={busy}>
            {t.save}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
