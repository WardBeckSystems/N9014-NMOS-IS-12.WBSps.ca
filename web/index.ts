/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * NMOS IS-12: a tab of the Discovery bay. This file is the whole face (Is12View).
 *
 * Why: the user asked for it (user, 2026-12-09: "a new tab in the discovery called NMOS IS-12 … all the
 * configuration advertisements for all the API blocks that are the module … a full IS-12 transmission system and full
 * IS-12 receivers to view the things out there"). The TAP does the work (GET / POST /api/is12, this repo's rust/).
 * The Discovery bay of the XTM mounts it.
 *
 * Each module shows its model number N9014 (the port of the node) at the top right, and IS-12 with its name at the foot:
 *
 *   NODE       ADVERTISE: each module on NMOS (registered, else peer to peer). CONTROL: controllers can Post to the
 *              TAP's API (off: read only). Add a ws:// IS-12 URL or an http:// NMOS node / Query API by hand.
 *   MODULES    The transmitters: one IS-12 device for each TAP module; its API blocks are its objects. Lit while a
 *              controller is connected. Click: opens it in the browser below (the TAP's own controller).
 *   HEARD      The receivers: each IS-12 device on the network (Bonjour nodes, registries, added by hand). Lit while
 *              open.
 *   DEVICE     The open one: its tree (blocks, managers, workers) and the clicked object's properties, live by
 *              subscription. Click a writable property to set it; an API block takes a POST.
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { registerApiHover, type ApiTarget } from '../../src/app/api-hover';
import { mountToolkit } from '../../src/modules/nmos';
import { tapBase } from '../../src/core/tap-base';

/** The TAP's address. Why: the face reads and writes /api/is12 there. */
const DAEMON = tapBase();
/** The time between two polls. Why: the tree follows the device live. */
const POLL_MS = 2000;

/** Escapes text for HTML. Why: names and values come from the network. */
const esc = (v: unknown) =>
  String(v ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]!));
/** Gives a property id as "<level>p<index>". Why: the edit keys and data attributes use it. */
const idKey = (id: any) => `${id?.level}p${id?.index}`;
/** Gives a property's value, short: JSON text as its JSON, a cut one as its preview. Why: one line for each property. */
const show = (v: any): string => {
  if (v === null || v === undefined) return '—';
  if (v?._cut) return `${v.preview}… (${Math.round(v.size / 1024)} kB)`;
  if (typeof v === 'string') {
    const t = v.trim();
    if ((t.startsWith('{') || t.startsWith('[')) && t.length > 2) { try { return JSON.stringify(JSON.parse(t)); } catch { /* text */ } }
    return v;
  }
  return JSON.stringify(v);
};

/**
 * The IS-12 face: the NODE module, the MODULES and HEARD racks, and the DEVICE browser.
 *
 * Why: the Discovery bay builds one for its IS-12 tab.
 */
export class Is12View {
  private d: any = null;
  private online: boolean | null = null;
  /** The device open in the browser (its ws:// URL) and the object picked in it. */
  private href = '';
  private oid = 1;
  private editing = '';
  private key = '';
  /** The answer of the last Set or Post on the open object. Why: the poll after it draws the object again. */
  private msg = { text: '', bad: false };

  constructor(private el: HTMLElement) {}

  /** Writes the face, mounts the NMOS TOOLKIT key, and starts the poll while a module shows. Why: the bay calls it one time. */
  build(): this {
    this.el.innerHTML = `
      <section class="dv-m498 is12-tools" data-rack-break="page" data-rack-group="NMOS IS-12" aria-label="NMOS IS-12">
        <div class="dv-m498-top"><span>WBS</span><i class="dv-screw"></i><span>N9014</span></div><div class="wbs-mod-does">IS-12 NODE</div>
        <div class="is12-keys">
          <button type="button" class="dv-key" data-is12="advertise" title="Every TAP module on NMOS as an IS-12 device">ADVERTISE</button>
          <button type="button" class="dv-key" data-is12="control" title="Controllers may POST to the TAP's API (off: read only)">CONTROL</button>
        </div>
        <div class="is12-mode" data-is12-mode></div>
        <!-- the NMOS TOOLKIT key (NMOS-IS-04.WBSps.ca/web/toolkit.ts; user, 2026-12-09: "a button an an IS-12 and IS-07 module") -->
        <div data-nmos-kit></div>
        <div class="dv-add">
          <textarea rows="3" spellcheck="false" data-is12-url placeholder="ws://host:port/x-nmos/ncp/v1.0/… or http://node:port" aria-label="IS-12 device or NMOS node to add"></textarea>
          <div class="dv-add-row"><button type="button" class="dv-btn" data-is12-act="add">Add</button></div>
        </div>
        <i class="dv-screw dv-screw-bottom"></i>
      </section>
      <div class="dv-rack is12-rack" data-is12-list="mine"></div>
      <div class="dv-rack is12-rack" data-is12-list="heard"></div>
      <section class="dv-m498 is12-device" data-rack-units="2" style="--rack-units:2" aria-label="The open IS-12 device">
        <div class="dv-m498-top"><span>WBS</span><i class="dv-screw"></i><span>N9014</span></div><div class="wbs-mod-does" data-is12-title>IS-12 DEVICE</div>
        <div class="is12-tree" data-is12-tree></div>
        <div class="is12-props" data-is12-props></div>
        <i class="dv-screw dv-screw-bottom"></i>
      </section>`;
    mountToolkit(this.el.querySelector<HTMLElement>('[data-nmos-kit]')!);
    this.el.addEventListener('click', (e) => this.click(e));
    this.el.addEventListener('keydown', (e) => this.keydown(e as KeyboardEvent));
    registerApiHover((el) => this.apiOf(el));
    // Poll while a module of it shows (the bay itself is display: contents in the Rack: no box to watch).
    const timer = new ShownTimer(POLL_MS, () => this.poll());
    this.el.querySelectorAll('.is12-tools, .is12-device').forEach((m) => timer.watch(m));
    return this;
  }

  /** Reads /api/is12 (with the open device), then renders. Why: the timer and each action call it. */
  private poll(): void {
    const q = this.href ? `?open=${encodeURIComponent(this.href)}` : '';
    fetch(`${DAEMON}/api/is12${q}`, { cache: 'no-store' })
      .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
      .then((d) => { this.online = true; this.d = d; this.render(); })
      .catch(() => { this.online = false; this.d = null; this.render(); });
  }

  /** POSTs to /api/is12, and renders the new state when the reply has it. Why: each key and edit writes through it. */
  private post(body: unknown): Promise<any> {
    return fetch(`${DAEMON}/api/is12`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
      .then((r) => r.json())
      .then((d) => {
        if (d?.transmit) { this.d = d; this.key = ''; this.render(); }
        return d;
      });
  }

  /** Gives an object of the open tree (the picked one by default). Why: render and edit read it. */
  private obj(oid = this.oid): any {
    return (this.d?.receive?.open?.objects ?? []).find((o: any) => o.oid === oid);
  }

  /** Handles each click: keys, add, remove, open, pick, edit and POST. Why: one listener for the whole face. */
  private click(e: Event): void {
    const t = e.target as HTMLElement;
    const k = t.closest<HTMLElement>('[data-is12]')?.dataset.is12;
    if (k && this.d) { this.post({ [k]: !this.d.transmit?.[k] }); return; }
    const act = t.closest<HTMLElement>('[data-is12-act]')?.dataset.is12Act;
    if (act === 'add') {
      const box = this.el.querySelector<HTMLTextAreaElement>('[data-is12-url]')!;
      const v = box.value.trim();
      if (!v) return;
      this.post({ add: v }).then((d) => { if (d?.error) alert(d.error); else if (v.startsWith('ws')) this.open(v); });
      box.value = '';
      return;
    }
    const rm = t.closest<HTMLElement>('[data-is12-rm]')?.dataset.is12Rm;
    if (rm) { e.stopPropagation(); this.post({ remove: rm }); if (this.href === rm) this.open(''); return; }
    const row = t.closest<HTMLElement>('[data-is12-open]')?.dataset.is12Open;
    if (row !== undefined) { this.open(this.href === row ? '' : row); return; }
    const o = t.closest<HTMLElement>('[data-is12-oid]')?.dataset.is12Oid;
    if (o) { this.oid = +o; this.msg = { text: '', bad: false }; this.editing = ''; this.key = ''; this.render(); return; }
    const p = t.closest<HTMLElement>('[data-is12-set]')?.dataset.is12Set;
    if (p && this.editing !== p) { this.editing = p; this.key = ''; this.render(); this.el.querySelector<HTMLInputElement>('.is12-edit')?.focus(); return; }
    if (act === 'post') {
      const body = this.el.querySelector<HTMLTextAreaElement>('[data-is12-body]')?.value.trim() || '{}';
      this.invoke({ level: 3, index: 1 }, { body });
    }
  }

  /** Enter sets the edited property (in its own type); Escape stops the edit. Why: a property is set in place. */
  private keydown(e: KeyboardEvent): void {
    const inp = e.target as HTMLInputElement;
    if (!inp.classList?.contains('is12-edit')) return;
    if (e.key === 'Escape') { this.editing = ''; this.key = ''; this.render(); return; }
    if (e.key !== 'Enter') return;
    const prop = (this.obj()?.props ?? []).find((x: any) => idKey(x.id) === this.editing);
    if (!prop) return;
    const raw = inp.value;
    // The property's own type: a boolean, a number, text, or null when empty and nullable.
    let value: unknown = raw;
    if (raw === '' && prop.nullable) value = null;
    else if (prop.typeName === 'NcBoolean') value = /^(1|true|on|yes)$/i.test(raw.trim());
    else if (/^Nc(U?Int|Float)/.test(prop.typeName ?? '')) value = Number(raw);
    else if (!prop.typeName) { try { value = JSON.parse(raw); } catch { value = raw; } }
    this.post({ set: { href: this.href, oid: this.oid, id: prop.id, value } }).then((d) => this.result(d));
    this.editing = '';
  }

  /** Invokes a method on the picked object. Why: an API block's Post. */
  private invoke(methodId: unknown, args: unknown): void {
    this.post({ invoke: { href: this.href, oid: this.oid, methodId, arguments: args } }).then((d) => this.result(d));
  }

  /** Shows a command's result (OK or the error), then polls. Why: the user sees if a Set or Post worked. */
  private result(d: any): void {
    const r = d?.result;
    const msg = d?.error ?? (r && r.status !== 200 ? `${r.status} ${r.errorMessage ?? ''}` : '');
    this.msg = { text: msg || 'OK', bad: !!msg };
    this.key = '';
    this.poll();
  }

  /** Opens a device in the browser ('' closes it). Why: a click on a row. */
  private open(href: string): void {
    this.href = href;
    this.oid = 1;
    this.msg = { text: '', bad: false };
    this.editing = '';
    this.key = '';
    this.poll();
  }

  /** Gives N9014 modules of rows, 8 rows to a module (the rack lays them out). Why: the MODULES and HEARD racks. */
  private m498(label: string, rows: string[], empty: string): string {
    const chunks: string[][] = [];
    for (let i = 0; i < Math.max(1, rows.length); i += 8) chunks.push(rows.slice(i, i + 8));
    return chunks.map((c, i) => `<div class="dv-m498">
      <div class="dv-m498-top"><span>WBS</span><i class="dv-screw"></i><span>N9014</span></div><div class="wbs-mod-does">IS-12 ${label}${chunks.length > 1 ? ` ${i + 1}` : ''}</div>
      <div class="dv-m498-body">${c.length ? c.join('') : `<div class="dv-empty">${empty}</div>`}</div>
      <i class="dv-screw dv-screw-bottom"></i>
    </div>`).join('');
  }

  /** Writes the state into the face, only when it changed. Why: each poll and action calls it. */
  private render(): void {
    const mode = this.el.querySelector<HTMLElement>('[data-is12-mode]')!;
    if (this.online === false) {
      mode.textContent = 'NO TAP';
      this.el.querySelectorAll<HTMLElement>('[data-is12-list]').forEach((l) => { l.innerHTML = ''; });
      return;
    }
    const d = this.d;
    if (!d) return;
    // A value or a POST body that the user types stays: no poll draws over it.
    const at = document.activeElement;
    if (this.key && at?.matches('input, textarea') && at.closest('[data-is12-props]')) return;
    const tx = d.transmit ?? {}, rx = d.receive ?? {}, open = rx.open;
    const key = JSON.stringify([tx.advertise, tx.control, tx.registration, tx.port, tx.devices?.map((x: any) => [x.module, x.sessions?.length, x.blocks?.length]),
      rx.endpoints?.map((x: any) => x.href), rx.manual, this.href, this.oid, this.editing, open?.state, open?.notifications, open?.objects?.length,
      JSON.stringify(this.obj()?.props?.map((p: any) => p.value))]);
    if (key === this.key) return;
    this.key = key;

    this.el.querySelectorAll<HTMLElement>('[data-is12]').forEach((b) => {
      const on = !!tx[b.dataset.is12!];
      b.classList.toggle('dv-on', on);
      b.classList.toggle('is12-warn', on && b.dataset.is12 === 'control');
      b.setAttribute('aria-pressed', String(on));
    });
    const reg = tx.registration ?? {};
    mode.textContent = !tx.port ? 'PORT TAKEN' : !tx.advertise ? `OFF · :${tx.port}` : d.dry_run ? `DRY RUN · :${tx.port}`
      : reg.mode === 'registered' ? `REGISTERED · :${tx.port}` : reg.mode === 'peer-to-peer' ? `PEER TO PEER · :${tx.port}` : `STARTING · :${tx.port}`;
    mode.title = reg.registry ?? tx.node ?? '';

    const sel = (h: string) => (this.href === h ? ' dv-open' : '');
    const KEY = '<span class="dv-sq" aria-hidden="true"></span>';
    const mine = (tx.devices ?? []).map((x: any) => {
      const n = x.sessions?.length ?? 0;
      const sub = `${x.blocks?.length ?? 0} API${n ? ` · ${n} ctl` : ''}`;
      return `<div class="dv-row${sel(x.href)}${n ? ' dv-live' : ''}" data-is12-open="${esc(x.href)}" title="${esc(x.href)}"><span class="dv-strip">
        <span class="dv-name">${esc(String(x.module).toUpperCase())}</span><span class="dv-sub">${esc(sub)}</span></span>${KEY}</div>`;
    });
    this.el.querySelector('[data-is12-list="mine"]')!.innerHTML = this.m498('MODULES', mine, 'No modules');
    const manual = new Set(rx.manual ?? []);
    const heard = (rx.endpoints ?? []).filter((x: any) => !x.mine).map((x: any) => {
      const rm = manual.has(x.href) ? `<button type="button" class="dv-x" data-is12-rm="${esc(x.href)}" aria-label="Forget ${esc(x.label)}">×</button>` : '';
      return `<div class="dv-row${sel(x.href)}${open?.href === x.href && open?.state === 'live' ? ' dv-live' : ''}" data-is12-open="${esc(x.href)}" title="${esc(x.href)}"><span class="dv-strip">
        <span class="dv-name">${esc(x.label)}</span>${rm}<span class="dv-sub">${esc(x.node)}</span></span>${KEY}</div>`;
    });
    this.el.querySelector('[data-is12-list="heard"]')!.innerHTML = this.m498('HEARD', heard, 'Listening…');

    // The open device.
    const title = this.el.querySelector<HTMLElement>('[data-is12-title]')!;
    // A foot title in two halves keeps its text in data-does (src/modules/foot-title.ts): write it again as one.
    const setTitle = (s: string) => { if ((title.dataset.does ?? title.textContent) !== s) { title.classList.remove('does-split'); title.dataset.does = s; title.textContent = s; } };
    if (!this.href) {
      setTitle('IS-12 DEVICE');
      this.el.querySelector('[data-is12-tree]')!.innerHTML = '<div class="is12-hint">Click a module or a device heard: its blocks, live</div>';
      this.el.querySelector('[data-is12-props]')!.innerHTML = '';
      return;
    }
    // Its name; the state only while it is not live.
    const label = String((rx.endpoints ?? []).find((x: any) => x.href === this.href)?.label ?? this.href).split(' · ')[0];
    const st = open?.state ?? 'connecting';
    setTitle(`IS-12 ${st === 'live' ? label : `${label} · ${st.toUpperCase()}`}`);
    const objs: any[] = open?.objects ?? [];
    this.el.querySelector('[data-is12-tree]')!.innerHTML = open?.error ? `<div class="dv-err">${esc(open.error)}</div>`
      : objs.map((o) => `<div class="is12-obj${o.oid === this.oid ? ' is12-on' : ''}" data-is12-oid="${o.oid}" style="--is12-depth:${o.depth}" title="${esc(o.path.join('.'))} · oid ${o.oid}">
          <span class="is12-role">${esc(o.role)}</span><span class="is12-class">${esc(o.className ?? '')}</span></div>`).join('');
    const o = this.obj();
    if (!o) { this.el.querySelector('[data-is12-props]')!.innerHTML = ''; return; }
    const props = (o.props ?? []).map((p: any) => {
      const k = idKey(p.id), canSet = p.readOnly === false;
      const val = p.status !== 200 ? `<b class="dv-err">${esc(p.status)} ${esc(p.error ?? '')}</b>`
        : this.editing === k ? `<input class="is12-edit" value="${esc(typeof p.value === 'string' ? p.value : p.value === null ? '' : JSON.stringify(p.value))}" aria-label="${esc(p.name)}">`
        : `<span class="is12-val">${esc(show(p.value))}</span>`;
      return `<div class="is12-prop${canSet ? ' is12-rw' : ''}"${canSet ? ` data-is12-set="${k}"` : ''} title="${esc(`${k} ${p.typeName ?? 'any'}${p.sequence ? '[]' : ''}${canSet ? ' · click to set' : ' · read only'}`)}">
        <span class="is12-pname">${esc(p.name)}</span>${val}</div>`;
    }).join('');
    // An API block takes a POST (its Post method, 3m1),
    // only where the path takes a POST (its methods property tells).
    const methods = (o.props ?? []).find((p: any) => p.name === 'methods')?.value;
    const post = (o.methods ?? []).some((m: any) => m.name === 'Post' && m.id?.level === 3 && m.id?.index === 1)
      && (!Array.isArray(methods) || methods.includes('POST'));
    const tools = post ? `<div class="dv-add"><textarea rows="2" spellcheck="false" data-is12-body placeholder="{ JSON body }" aria-label="POST body"></textarea>
        <div class="dv-add-row"><button type="button" class="dv-btn" data-is12-act="post">POST</button></div></div>` : '';
    this.el.querySelector('[data-is12-props]')!.innerHTML = `<div class="is12-head">${esc(o.path.join('.'))} · oid ${o.oid}</div>${props}${tools}<div class="is12-msg${this.msg.bad ? ' dv-bad' : ''}" data-is12-msg>${esc(this.msg.text)}</div>`;
  }

  /** Tells what a control here is on the TAP, for the card that a resting pointer opens. Why: the API hover card. */
  private apiOf(el: Element): ApiTarget | null {
    if (!this.el.contains(el)) return null;
    const h = el as HTMLElement, d = h.dataset, D = this.d ?? {};
    const module = 'N9014 NMOS IS-12';
    const does = "The TAP's modules as NMOS IS-12 devices, and an IS-12 controller for the devices out there";
    if (d.is12) {
      const on = !!D.transmit?.[d.is12];
      return { module, does, control: d.is12.toUpperCase(), value: on ? 'on' : 'off', range: 'true | false', method: 'POST', path: '/api/is12', body: { [d.is12]: !on }, read: `/api/is12 → transmit.${d.is12}` };
    }
    if (d.is12Open !== undefined) {
      return { module, does, control: h.querySelector('.dv-name')?.textContent ?? '', value: d.is12Open, method: 'GET', path: `/api/is12?open=${d.is12Open}`, read: '/api/is12 → receive.open' };
    }
    if (d.is12Set) {
      return { module, does, control: d.is12Set, value: h.querySelector('.is12-val')?.textContent ?? '', method: 'POST', path: '/api/is12',
        body: { set: { href: this.href, oid: this.oid, id: { level: +d.is12Set.split('p')[0], index: +d.is12Set.split('p')[1] }, value: '…' } }, read: '/api/is12 → receive.open.objects[].props' };
    }
    return null;
  }
}
