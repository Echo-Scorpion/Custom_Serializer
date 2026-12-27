/** One outstanding request at a time over the pilot's persistent pipes. */
import { spawn } from "node:child_process";

const requestSize = 8;
const replySize = 28;
export const framingBytes = requestSize + replySize;

export function relay(executable, python) {
  const child = spawn(executable, ["relay", python], {
    stdio: ["pipe", "pipe", "inherit"],
    windowsHide: true,
  });
  const exit = new Promise((resolve) => {
    child.on("error", (err) => resolve(err));
    child.on("exit", (code) => resolve(code));
  });
  const chunks = child.stdout[Symbol.asyncIterator]();
  let unread = Buffer.alloc(0);
  async function take(n) {
    if (unread.length >= n) {
      const data = unread.subarray(0, n);
      unread = unread.subarray(n);
      return data;
    }
    const result = Buffer.alloc(n);
    let at = 0;
    while (at < n) {
      if (!unread.length) {
        const next = await chunks.next();
        if (next.done) throw new Error("Incomplete relay response");
        unread = next.value;
      }
      const used = Math.min(n - at, unread.length);
      unread.copy(result, at, 0, used);
      unread = unread.subarray(used);
      at += used;
    }
    return result;
  }
  let busy = false;
  return {
    async request(writer, workload, count, changed, revision) {
      if (busy) throw new Error("Wait for the previous response");
      busy = true;
      try {
        const call = Buffer.alloc(requestSize);
        call.writeUInt8(writer, 0);
        call.writeUInt8(workload, 1);
        call.writeUInt16LE(count, 2);
        call.writeUInt16LE(changed, 4);
        call.writeUInt16LE(revision, 6);
        child.stdin.write(call);
        const prefix = await take(replySize);
        const n = prefix.readUInt32LE(0);
        if (n > 1 << 20) throw new Error("Oversized relay response");
        return {
          body: await take(n),
          prepare: Number(prefix.readBigUInt64LE(4)),
          write: Number(prefix.readBigUInt64LE(12)),
          relay: Number(prefix.readBigUInt64LE(20)),
        };
      } finally {
        busy = false;
      }
    },
    async close() {
      child.stdin.end();
      const code = await exit;
      if (code !== 0) throw new Error("Relay exited with " + code);
    },
  };
}
