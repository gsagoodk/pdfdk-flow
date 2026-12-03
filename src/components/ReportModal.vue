<script setup lang="ts">
// "Send fejlrapport": a failed job's record (errlog.rs) the user chooses to send to pdf.dk – the same
// list as PDF.dk Desktop's reports. What goes is shown in full first; the file goes only if they
// tick it (off by default: customer files are often confidential). Copying works offline.
import { computed, onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { Incident } from "../types";

const props = defineProps<{ code: string }>();
const emit = defineEmits<{ (e: "close"): void }>();

const inc = ref<Incident | null>(null);
const comment = ref("");
const email = ref("");
const withFile = ref(false);
const showAll = ref(false);
const copied = ref(false);
const status = ref<{ kind: "" | "busy" | "ok" | "bad"; text: string }>({ kind: "", text: "" });

onMounted(async () => {
  const list = await invoke<Incident[]>("get_incidents").catch(() => []);
  inc.value = list.find((i) => i.id === props.code) ?? null;
  try {
    const a = await invoke<{ user?: { email?: string } | null }>("get_auth_state");
    email.value = a?.user?.email ?? "";
  } catch { /* signed out */ }
});

const MAX = 100 * 1024 * 1024;
const fileOk = computed(() => !!inc.value?.fileOffer && inc.value.fileOffer.bytes > 0 && inc.value.fileOffer.bytes <= MAX);
const text = computed(() => {
  const i = inc.value;
  if (!i) return "";
  const env = Object.entries(i.env).map(([k, v]) => `${k}=${v}`).join(", ");
  const opts = i.opts && Object.keys(i.opts).length ? Object.entries(i.opts).map(([k, v]) => `${k}=${v}`).join(", ") : "";
  return [
    `${i.id} · ${i.time}`,
    `Tool: ${i.tool} (${i.op ?? ""})`,
    `Error: ${i.error.name}: ${i.error.message}`,
    opts && `Settings: ${opts}`,
    `App: ${env}`,
    i.file && `File: ${i.file.kind}, ${i.file.size}`,
    i.error.stack && `Stack:\n${i.error.stack}`,
  ].filter(Boolean).join("\n");
});

async function copy() {
  try {
    await navigator.clipboard.writeText(text.value + (comment.value.trim() ? `\n\n${comment.value.trim()}` : ""));
    copied.value = true;
  } catch { /* nothing to do */ }
}
async function send() {
  status.value = { kind: "busy", text: t("reportSending") };
  try {
    const ref = await invoke<string>("report_send", { code: props.code, comment: comment.value, email: email.value, withFile: withFile.value && fileOk.value });
    status.value = { kind: "ok", text: t("reportSent", { ref }) };
  } catch (e) {
    const m = String(e);
    const why = /HTTP 413/.test(m) ? t("reportTooLarge") : /HTTP 429/.test(m) ? t("reportTooMany") : m;
    status.value = { kind: "bad", text: t("reportNotSent", { e: why }) };
  }
}
</script>

<template>
  <div class="ov" @click.self="emit('close')">
    <div class="md card" role="dialog" aria-modal="true">
      <div class="md-h">
        <h3>{{ t("reportTitle") }}</h3>
        <button class="md-x" :aria-label="t('reportClose')" @click="emit('close')">×</button>
      </div>
      <div class="md-b">
        <p class="rp-intro">{{ t("reportIntro") }}</p>
        <div v-if="inc" class="rp-sum">
          <b class="mono">{{ inc.id }}</b> · {{ inc.tool }}
          <div class="rp-msg">{{ inc.error.message }}</div>
        </div>
        <div class="field">
          <label>{{ t("reportWhat") }}</label>
          <textarea v-model="comment" class="input" rows="3" />
        </div>
        <div class="field">
          <label>{{ t("reportEmail") }}</label>
          <input v-model="email" class="input" type="email" autocomplete="email" />
        </div>
        <label v-if="inc?.fileOffer" class="rp-file" :class="{ dim: !fileOk }">
          <input v-model="withFile" type="checkbox" :disabled="!fileOk" />
          <span>{{ fileOk ? t("reportWithFile", { name: inc.fileOffer.name, mb: (inc.fileOffer.bytes / 1048576).toFixed(1) }) : t("reportTooBig") }}</span>
        </label>
        <button class="rp-link" @click="showAll = !showAll">{{ showAll ? t("reportHide") : t("reportShow") }}</button>
        <pre v-if="showAll" class="rp-pre mono">{{ text }}</pre>
        <p v-if="status.text" class="rp-status" :class="status.kind">{{ status.text }}</p>
        <div class="rp-act">
          <button class="btn" @click="copy">{{ copied ? t("reportCopied") : t("reportCopy") }}</button>
          <button v-if="status.kind !== 'ok'" class="btn btn-primary" :disabled="status.kind === 'busy' || !inc" @click="send">{{ t("reportSend") }}</button>
          <button v-else class="btn btn-primary" @click="emit('close')">{{ t("reportClose") }}</button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ov { position: fixed; inset: 0; background: rgba(15, 17, 23, .45); display: grid; place-items: center; z-index: 50; }
.md { background: var(--panel); width: 480px; max-width: calc(100vw - 40px); max-height: calc(100vh - 60px); display: flex; flex-direction: column; }
.md-h { display: flex; align-items: center; justify-content: space-between; padding: 16px 18px 12px; border-bottom: 1px solid var(--cardline); }
.md-h h3 { font-size: 15px; }
.md-x { width: 28px; height: 28px; border: 0; border-radius: 8px; background: transparent; color: var(--muted); font-size: 20px; cursor: pointer; }
.md-x:hover { background: var(--inset); color: var(--text); }
.md-b { padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; overflow: auto; }
.rp-intro { margin: 0; font-size: 12.5px; line-height: 1.45; color: var(--text2); }
.rp-sum { background: var(--inset); border-radius: 10px; padding: 9px 12px; font-size: 13px; }
.rp-msg { color: var(--muted); font-size: 12px; margin-top: 2px; }
textarea.input { resize: vertical; }
.rp-file { display: flex; gap: 8px; align-items: flex-start; font-size: 12.5px; line-height: 1.4; cursor: pointer; }
.rp-file input { margin-top: 2px; accent-color: var(--brand); }
.dim { opacity: .6; }
.rp-link { align-self: flex-start; border: 0; background: none; color: var(--brand); cursor: pointer; padding: 0; font-size: 12.5px; }
.rp-pre { margin: 0; padding: 10px 12px; background: var(--inset); border-radius: 10px; font-size: 11px; max-height: 220px; overflow: auto; white-space: pre-wrap; user-select: text; }
.rp-status { margin: 0; font-size: 12.5px; }
.rp-status.bad { color: var(--bad); }
.rp-status.ok { color: var(--ok, #16a34a); }
.rp-act { display: flex; justify-content: flex-end; gap: 8px; }
</style>
