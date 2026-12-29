import { useEffect, useRef, useState } from "react";
import { messageOf } from "../api";
import type { Directory } from "../directory";
import { useT } from "../i18n";
import { quotePath } from "../upload";

interface Options {
  directory: Directory | null;
  machine: string;
  /** Largest file the machine takes, or 0. */
  limit: number;
  /** Types text at the prompt. Returns false if nothing can be typed now. */
  type: (text: string) => boolean;
  say: (notice: string) => void;
}

export interface Sending {
  name: string;
  percent: number;
}

const MEGABYTE = 1024 * 1024;

/** Sends files to the machine, one after the other, and types where they are. */
export function useUploads({ directory, machine, limit, type, say }: Options) {
  const t = useT();
  const [sending, setSending] = useState<Sending | null>(null);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);

  const send = async (files: File[]) => {
    if (files.length === 0) return;
    if (!directory || limit === 0) return say(t.takesNoFiles);
    if (running.current) return say(t.stillSending);
    const large = files.find((file) => file.size > limit);
    if (large) return say(t.tooLarge(large.name, Math.floor(limit / MEGABYTE)));
    const controller = new AbortController();
    running.current = controller;
    const paths: string[] = [];
    try {
      for (const file of files) {
        const show = (stored: number) =>
          setSending({ name: file.name, percent: file.size === 0 ? 100 : Math.floor((100 * stored) / file.size) });
        show(0);
        paths.push(quotePath(await directory.upload(machine, file, show, controller.signal)));
      }
    } catch (error) {
      if (!controller.signal.aborted) say(messageOf(error));
    } finally {
      running.current = null;
      setSending(null);
    }
    // A space, so that the next words or files do not run into it.
    if (paths.length > 0 && !type(`${paths.join(" ")} `)) say(t.savedAs(paths.join(" ")));
  };
  return { sending, send, cancel: () => running.current?.abort() };
}

/** The files in what was dropped, pasted or chosen. A folder counts as an empty file, so it is left out. */
export function filesOf(data: DataTransfer | null): File[] {
  const items = [...(data?.items ?? [])].filter((item) => item.kind === "file");
  const folder = (item: DataTransferItem) => item.webkitGetAsEntry()?.isDirectory ?? false;
  return items.filter((item) => !folder(item)).flatMap((item) => item.getAsFile() ?? []);
}
