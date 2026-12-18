import { renameSync, rmSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// Per-launch metadata only. Never persist prompts, messages or credentials.
export default function observe(pi) {
    const source = fileURLToPath(import.meta.url);
    const marker = source + ".current";
    const clear = () => rmSync(marker, { force: true });
    pi.on("session_shutdown", (event) => {
        if (event.reason !== "quit") clear();
    });
    pi.on("session_start", (_, ctx) => {
        rmSync(source + ".starting", { force: true });
        clear();
        const file = ctx.sessionManager.getSessionFile();
        if (!file) return;
        const record = { pid: process.pid, id: ctx.sessionManager.getSessionId(), file };
        writeFileSync(marker + ".tmp", JSON.stringify(record), { flag: "wx" });
        renameSync(marker + ".tmp", marker);
    });
}
