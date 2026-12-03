<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount } from "vue";
import { Channel, invoke } from "@tauri-apps/api/core";
import { t, bi } from "../i18n";
import type { ToolDefinition, ToolOption } from "../types";

const props = defineProps<{ tool: ToolDefinition; values: Record<string, unknown>; entryKey?: string | null; scope?: string }>();
const emit = defineEmits<{ (e: "close"): void; (e: "saved"): void }>();

// start from the schema defaults, then whatever the user saved
const form = ref<Record<string, unknown>>(
  Object.fromEntries(props.tool.options.map((o) => [o.name, props.values[o.name] ?? o.default])),
);
// Tjek til tryk: how bleed is made only matters when it fixes
// Add Bleed: crop marks are a setting only for the bleed made on this computer (pdf.dk's methods add their own)
const visible = computed(() => props.tool.options.filter((o) => o.type !== "hidden" && !(props.tool.id === "preflight" && (o.name === "fix_bleed" || o.name === "marks") && !form.value.fix) && !(props.tool.id === "bleed" && o.name === "marks" && form.value.method !== "generative")));
const busy = ref(false);
const error = ref("");

function invalid(): string {
  for (const o of visible.value) {
    const v = form.value[o.name];
    if (o.required && (v === "" || v == null)) return `${bi(o.label)}: ${t("required")}`;
    if (o.type === "text" && typeof v === "string") {
      if (o.min != null && v.length > 0 && v.length < o.min) return `${bi(o.label)}: ≥ ${o.min}`;
      if (o.max != null && v.length > o.max) return `${bi(o.label)}: ≤ ${o.max}`;
    }
    if (o.type === "number") {
      const n = Number(v);
      if (Number.isNaN(n)) return `${bi(o.label)}: ?`;
      if (o.min != null && n < o.min) return `${bi(o.label)}: ≥ ${o.min}`;
      if (o.max != null && n > o.max) return `${bi(o.label)}: ≤ ${o.max}`;
    }
  }
  return "";
}

async function save() {
  error.value = invalid();
  if (error.value) return;
  busy.value = true;
  try {
    const out: Record<string, unknown> = { ...form.value };
    for (const o of props.tool.options) {
      if (o.type === "number") out[o.name] = Number(out[o.name]);
      if (o.type === "text" && (out[o.name] === "" || out[o.name] == null) && !o.required) delete out[o.name];
    }
    await invoke("update_tool_options", { toolId: props.tool.id, options: out, key: props.entryKey ?? null });
    emit("saved");
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}

// Add Bleed › Generative (AI, on this computer): the image model (genbleed/fillmodel.rs)
interface ModelStatus { installed: boolean; bytes: number; downloadBytes: number; downloading: boolean; shared: boolean }
// …and Tjek til tryk fixing missing bleed generatively
const isGen = computed(() => (props.tool.id === "bleed" && form.value.method === "generative") || (props.tool.id === "preflight" && !!form.value.fix && (form.value.fix_bleed ?? "gen") === "gen"));
const model = ref<ModelStatus | null>(null);
const dl = ref<{ frac: number; phase: string } | null>(null);
const mb = computed(() => Math.round((model.value?.downloadBytes ?? 0) / 1e6));
async function refreshModel() {
  try { model.value = await invoke<ModelStatus>("fill_model_status"); } catch { model.value = null; }
}
async function downloadModel() {
  error.value = "";
  const ch = new Channel<{ done: number; total: number; phase: string }>();
  ch.onmessage = (p) => (dl.value = { frac: p.total ? p.done / p.total : 0, phase: p.phase });
  dl.value = { frac: 0, phase: "download" };
  try {
    await invoke("fill_model_download", { onProgress: ch });
  } catch (e) {
    if (String(e) !== "fill:cancelled") error.value = String(e);
  } finally {
    dl.value = null;
    await refreshModel();
  }
}
const stopModel = () => invoke("fill_model_cancel").catch(() => {});
async function deleteModel() {
  try { await invoke("fill_model_delete"); } catch (e) { error.value = String(e); }
  await refreshModel();
}

// Tjek til tryk › Besked til kunden: the language model (genbleed/ai – Apple's, or the open model file)
interface LmStatus { backend: "apple" | "llama" | null; apple: string; llamaBuilt: boolean; modelInstalled: boolean; modelShared: boolean; modelBytes: number; modelPublished: boolean; downloading: boolean }
const wantsLm = computed(() => props.tool.id === "preflight" && !!form.value.summary);
const lm = ref<LmStatus | null>(null);
const lmDl = ref<{ frac: number; phase: string } | null>(null);
const lmGb = computed(() => ((lm.value?.modelBytes ?? 0) / 1e9).toFixed(1));
async function refreshLm() {
  try { lm.value = await invoke<LmStatus>("ai_status"); } catch { lm.value = null; }
}
async function downloadLm() {
  error.value = "";
  const ch = new Channel<{ done: number; total: number; phase: string }>();
  ch.onmessage = (p) => (lmDl.value = { frac: p.total ? p.done / p.total : 0, phase: p.phase });
  lmDl.value = { frac: 0, phase: "download" };
  try {
    await invoke("ai_model_download", { onProgress: ch });
  } catch (e) {
    if (String(e) !== "ai:cancelled") error.value = String(e);
  } finally {
    lmDl.value = null;
    await refreshLm();
  }
}
const stopLm = () => invoke("ai_model_cancel").catch(() => {});
async function deleteLm() {
  try { await invoke("ai_model_delete"); } catch (e) { error.value = String(e); }
  await refreshLm();
}

function choiceKey(o: ToolOption, v: unknown) {
  return `${o.name}:${String(v)}`;
}
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") { e.stopPropagation(); emit("close"); }
}
onMounted(() => {
  window.addEventListener("keydown", onKey, true);
  if (props.tool.id === "bleed" || props.tool.id === "preflight") void refreshModel();
  if (props.tool.id === "preflight") void refreshLm();
});
onBeforeUnmount(() => window.removeEventListener("keydown", onKey, true));
</script>

<template>
  <div class="ov" @click.self="emit('close')">
    <div class="md card" role="dialog" aria-modal="true">
      <div class="md-h">
        <h3>{{ t("optionsFor", { tool: bi(tool.name) }) }}</h3>
        <button class="md-x" :aria-label="t('close')" @click="emit('close')">×</button>
      </div>
      <div class="md-b">
        <p v-if="scope" class="md-scope">{{ scope }}</p>
        <p v-if="!visible.length" class="md-empty">{{ t("noOptions") }}</p>
        <div v-for="o in visible" :key="o.name" class="field">
          <template v-if="o.type === 'boolean'">
            <label class="md-row">
              <button type="button" class="switch" :class="{ on: !!form[o.name] }" :aria-pressed="!!form[o.name]" @click="form[o.name] = !form[o.name]"></button>
              <span>{{ bi(o.label) }}</span>
            </label>
          </template>
          <template v-else>
            <label :for="'opt-' + o.name">{{ bi(o.label) }}<span v-if="o.required" class="req"> *</span></label>
            <select v-if="o.type === 'select'" :id="'opt-' + o.name" v-model="form[o.name]" class="input">
              <option v-for="c in o.choices" :key="choiceKey(o, c.value)" :value="c.value">{{ bi(c.label) }}</option>
            </select>
            <input
              v-else-if="o.type === 'number'"
              :id="'opt-' + o.name"
              v-model="form[o.name]"
              class="input"
              type="number"
              :min="o.min ?? undefined"
              :max="o.max ?? undefined"
              :step="o.step ?? 1"
            />
            <input
              v-else
              :id="'opt-' + o.name"
              v-model="form[o.name]"
              class="input"
              :type="o.secret ? 'password' : 'text'"
              :maxlength="o.max ?? undefined"
              autocomplete="off"
            />
          </template>
        </div>
        <div v-if="isGen" class="gen">
          <b>{{ t("genTitle") }}</b>
          <p>{{ t("genAbout", { mb }) }}</p>
          <template v-if="dl">
            <div class="gen-bar"><span :style="{ width: Math.round(dl.frac * 100) + '%' }"></span></div>
            <div class="gen-row">
              <span>{{ dl.phase === "check" ? t("genChecking") : t("genDownloading", { pct: Math.round(dl.frac * 100) }) }}</span>
              <button class="btn" @click="stopModel">{{ t("genStop") }}</button>
            </div>
          </template>
          <template v-else-if="model?.installed">
            <p class="gen-ok">{{ model.shared ? t("genShared") : t("genInstalled") }}</p>
            <button v-if="!model.shared" class="btn" @click="deleteModel">{{ t("genDelete") }}</button>
          </template>
          <template v-else>
            <p class="gen-warn">{{ t("genMissing") }}</p>
            <button class="btn btn-primary" @click="downloadModel">{{ t("genDownload", { mb }) }}</button>
          </template>
        </div>
        <div v-if="wantsLm" class="gen">
          <b>{{ t("lmTitle") }}</b>
          <p>{{ t("lmAbout") }}</p>
          <template v-if="lmDl">
            <div class="gen-bar"><span :style="{ width: Math.round(lmDl.frac * 100) + '%' }"></span></div>
            <div class="gen-row">
              <span>{{ lmDl.phase === "check" ? t("genChecking") : t("genDownloading", { pct: Math.round(lmDl.frac * 100) }) }}</span>
              <button class="btn" @click="stopLm">{{ t("genStop") }}</button>
            </div>
          </template>
          <p v-else-if="lm?.backend === 'apple'" class="gen-ok">{{ t("lmApple") }}</p>
          <template v-else-if="lm?.modelInstalled">
            <p class="gen-ok">{{ lm.modelShared ? t("lmShared") : t("lmInstalled") }}</p>
            <button v-if="!lm.modelShared" class="btn" @click="deleteLm">{{ t("lmDelete") }}</button>
          </template>
          <template v-else-if="lm?.llamaBuilt && lm.modelPublished">
            <p class="gen-warn">{{ t("lmMissing") }}</p>
            <button class="btn btn-primary" @click="downloadLm">{{ t("lmDownload", { gb: lmGb }) }}</button>
          </template>
          <p v-else class="gen-warn">{{ lm?.apple === "notEnabled" ? t("lmEnableApple") : t("lmNone") }}</p>
        </div>
        <div v-if="error" class="md-err">{{ error }}</div>
      </div>
      <div class="md-f">
        <button class="btn" @click="emit('close')">{{ t("cancel") }}</button>
        <button class="btn btn-primary" :disabled="busy" @click="save">{{ t("save") }}</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.md-scope { margin: 0 0 14px; font-size: 12.5px; line-height: 1.45; color: var(--text2); }
.ov { position: fixed; inset: 0; background: rgba(15, 17, 23, .45); display: grid; place-items: center; z-index: 50; }
.md { background: var(--panel); width: 440px; max-width: calc(100vw - 40px); max-height: calc(100vh - 60px); display: flex; flex-direction: column; }
.md-h { display: flex; align-items: center; justify-content: space-between; padding: 16px 18px 12px; border-bottom: 1px solid var(--cardline); }
.md-h h3 { font-size: 15px; }
.md-x { width: 28px; height: 28px; border: 0; border-radius: 8px; background: transparent; color: var(--muted); font-size: 20px; cursor: pointer; }
.md-x:hover { background: var(--inset); color: var(--text); }
.md-b { padding: 16px 18px; display: flex; flex-direction: column; gap: 14px; overflow: auto; }
.md-empty { margin: 0; color: var(--muted); }
.md-row { display: flex; align-items: center; gap: 10px; cursor: pointer; text-transform: none; letter-spacing: 0; font-size: 13px; color: var(--text); font-weight: 600; }
.req { color: var(--bad); }
.gen { background: var(--inset); border-radius: 10px; padding: 12px; display: flex; flex-direction: column; gap: 8px; font-size: 12.5px; line-height: 1.45; }
.gen p { margin: 0; color: var(--text2); }
.gen .gen-ok { color: var(--text); }
.gen .gen-warn { color: var(--text); }
.gen-bar { height: 6px; border-radius: 3px; background: var(--cardline); overflow: hidden; }
.gen-bar span { display: block; height: 100%; background: var(--accent, #3b4be8); }
.gen-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.gen .btn { align-self: flex-start; }
.md-err { background: var(--badSoft); color: var(--bad); border-radius: 9px; padding: 9px 11px; font-size: 12.5px; }
.md-f { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 18px 16px; border-top: 1px solid var(--cardline); }
</style>
