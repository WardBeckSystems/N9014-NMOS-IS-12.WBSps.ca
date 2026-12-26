/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * NMOS (Networked Media Open Specifications) IS-12 (Interface Specification 12): a tab of the Discovery bay. This file is the whole face (Is12View).
 *
 * Why: the user asked for it (user, 2026-12-09: "a new tab in the discovery called NMOS IS-12 … all the
 * configuration advertisements for all the API (Application Programming Interface) blocks that are the module … a full IS-12 transmission system and full
 * IS-12 receivers to view the things out there"). The TAP does the work (GET / POST /api/is12, this repository's rust/).
 * The Discovery bay of the XTM (Ward-Beck XTM console) mounts it.
 *
 * Each module shows its model number N9014 (the port of the node) at the top right, and IS-12 with its name at the foot:
 *
 *   NODE       ADVERTISE: each module on NMOS (registered, else peer to peer). CONTROL: controllers can Post to the
 *              TAP's API (off: read only). Add a ws:// IS-12 URL (Uniform Resource Locator) or an http:// NMOS node / Query API by hand.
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
import { tell } from '../../src/app/ask';

/** The TAP's address. Why: the face reads and writes /api/is12 there. */
const DAEMON = tapBase();
/** The time between two polls. Why: the tree follows the device live. */
const POLL_MILLISECONDS = 2000;

/** Escapes text for HTML (HyperText Markup Language). Why: names and values come from the network. */
const escapeHtml = (text: unknown) =>
  String(text ?? '').replace(/[&<>"]/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[character]!));
/** Gives a property id as "<level>p<index>". Why: the edit keys and data attributes use it. */
const idKey = (id: any) => `${id?.level}p${id?.index}`;
/** Gives a property's value, short: JSON (JavaScript Object Notation) text as its JSON, a cut one as its preview. Why: one line for each property. */
const show = (value: any): string => {
  if (value === null || value === undefined) return '—';
  if (value?._cut) return `${value.preview}… (${Math.round(value.size / 1024)} kB)`;
  if (typeof value === 'string') {
    const trimmed = value.trim();
    if ((trimmed.startsWith('{') || trimmed.startsWith('[')) && trimmed.length > 2) { try { return JSON.stringify(JSON.parse(trimmed)); } catch { /* text */ } }
    return value;
  }
  return JSON.stringify(value);
};

/**
 * The IS-12 face: the NODE module, the MODULES and HEARD racks, and the DEVICE browser.
 *
 * Why: the Discovery bay builds one for its IS-12 tab.
 */
export class Is12View {
  private data: any = null;
  private online: boolean | null = null;
  /** The device open in the browser (its ws:// URL) and the object picked in it. */
  private href = '';
  private oid = 1;
  private editing = '';
  private key = '';
  /** The answer of the last Set or Post on the open object. Why: the poll after it draws the object again. */
  private message = { text: '', bad: false };

  constructor(private element: HTMLElement) {}

  /** Writes the face, mounts the NMOS TOOLKIT key, and starts the poll while a module shows. Why: the bay calls it one time. */
  build(): this {
    this.element.innerHTML = `
      <section class="dv-m498 is12-tools" data-rack-break="page" data-rack-group="NMOS IS-12" aria-label="NMOS IS-12">
        <div class="dv-m498-top"><span>WBS</span><i class="dv-screw"></i><span>N9014</span></div><div class="wbs-mod-does">IS-12 NODE</div>
        <div class="is12-keys">
          <button type="button" class="wbs-key dv-key" data-is12="advertise" title="Every TAP module on NMOS as an IS-12 device">ADVERTISE</button>
          <button type="button" class="wbs-key dv-key" data-is12="control" title="Controllers may POST to the TAP's API (off: read only)">CONTROL</button>
        </div>
        <div class="is12-mode" data-is12-mode></div>
        <!-- the NMOS TOOLKIT key (NMOS-IS-04.WBSps.ca/web/toolkit.ts; user, 2026-12-09: "a button an an IS-12 and IS-07 module") -->
        <div data-nmos-kit></div>
        <div class="dv-add">
          <textarea rows="3" spellcheck="false" data-is12-url placeholder="ws://host:port/x-nmos/ncp/v1.0/… or http://node:port" aria-label="IS-12 device or NMOS node to add"></textarea>
          <div class="dv-add-row"><button type="button" class="wbs-key dv-btn" data-is12-act="add">Add</button></div>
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
    mountToolkit(this.element.querySelector<HTMLElement>('[data-nmos-kit]')!);
    this.element.addEventListener('click', (clickEvent) => this.click(clickEvent));
    this.element.addEventListener('keydown', (keyEvent) => this.keydown(keyEvent as KeyboardEvent));
    registerApiHover((hovered) => this.apiOf(hovered));
    // Poll while a module of it shows (the bay itself is display: contents in the Rack: no box to watch).
    const timer = new ShownTimer(POLL_MILLISECONDS, () => this.poll());
    this.element.querySelectorAll('.is12-tools, .is12-device').forEach((module) => timer.watch(module));
    return this;
  }

  /** Reads /api/is12 (with the open device), then renders. Why: the timer and each action call it. */
  private poll(): void {
    const query = this.href ? `?open=${encodeURIComponent(this.href)}` : '';
    fetch(`${DAEMON}/api/is12${query}`, { cache: 'no-store' })
      .then((response) => (response.ok ? response.json() : Promise.reject(response.status)))
      .then((reply) => { this.online = true; this.data = reply; this.render(); })
      .catch(() => { this.online = false; this.data = null; this.render(); });
  }

  /** POSTs to /api/is12, and renders the new state when the reply has it. Why: each key and edit writes through it. */
  private post(body: unknown): Promise<any> {
    return fetch(`${DAEMON}/api/is12`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
      .then((response) => response.json())
      .then((reply) => {
        if (reply?.transmit) { this.data = reply; this.key = ''; this.render(); }
        return reply;
      });
  }

  /** Gives an object of the open tree (the picked one by default). Why: render and edit read it. */
  private pickedObject(oid = this.oid): any {
    return (this.data?.receive?.open?.objects ?? []).find((candidate: any) => candidate.oid === oid);
  }

  /** Handles each click: keys, add, remove, open, pick, edit and POST. Why: one listener for the whole face. */
  private click(clickEvent: Event): void {
    const target = clickEvent.target as HTMLElement;
    const switchKey = target.closest<HTMLElement>('[data-is12]')?.dataset.is12;
    if (switchKey && this.data) { this.post({ [switchKey]: !this.data.transmit?.[switchKey] }); return; }
    const act = target.closest<HTMLElement>('[data-is12-act]')?.dataset.is12Act;
    if (act === 'add') {
      const box = this.element.querySelector<HTMLTextAreaElement>('[data-is12-url]')!;
      const url = box.value.trim();
      if (!url) return;
      this.post({ add: url }).then((reply) => { if (reply?.error) void tell(reply.error); else if (url.startsWith('ws')) this.open(url); });
      box.value = '';
      return;
    }
    const removeUrl = target.closest<HTMLElement>('[data-is12-rm]')?.dataset.is12Rm;
    if (removeUrl) { clickEvent.stopPropagation(); this.post({ remove: removeUrl }); if (this.href === removeUrl) this.open(''); return; }
    const row = target.closest<HTMLElement>('[data-is12-open]')?.dataset.is12Open;
    if (row !== undefined) { this.open(this.href === row ? '' : row); return; }
    const oidText = target.closest<HTMLElement>('[data-is12-oid]')?.dataset.is12Oid;
    if (oidText) { this.oid = +oidText; this.message = { text: '', bad: false }; this.editing = ''; this.key = ''; this.render(); return; }
    const propertyKey = target.closest<HTMLElement>('[data-is12-set]')?.dataset.is12Set;
    if (propertyKey && this.editing !== propertyKey) { this.editing = propertyKey; this.key = ''; this.render(); this.element.querySelector<HTMLInputElement>('.is12-edit')?.focus(); return; }
    if (act === 'post') {
      const body = this.element.querySelector<HTMLTextAreaElement>('[data-is12-body]')?.value.trim() || '{}';
      this.invoke({ level: 3, index: 1 }, { body });
    }
  }

  /** Enter sets the edited property (in its own type); Escape stops the edit. Why: a property is set in place. */
  private keydown(keyEvent: KeyboardEvent): void {
    const input = keyEvent.target as HTMLInputElement;
    if (!input.classList?.contains('is12-edit')) return;
    if (keyEvent.key === 'Escape') { this.editing = ''; this.key = ''; this.render(); return; }
    if (keyEvent.key !== 'Enter') return;
    const property = (this.pickedObject()?.props ?? []).find((candidate: any) => idKey(candidate.id) === this.editing);
    if (!property) return;
    const raw = input.value;
    // The property's own type: a boolean, a number, text, or null when empty and nullable.
    let value: unknown = raw;
    if (raw === '' && property.nullable) value = null;
    else if (property.typeName === 'NcBoolean') value = /^(1|true|on|yes)$/i.test(raw.trim());
    else if (/^Nc(U?Int|Float)/.test(property.typeName ?? '')) value = Number(raw);
    else if (!property.typeName) { try { value = JSON.parse(raw); } catch { value = raw; } }
    this.post({ set: { href: this.href, oid: this.oid, id: property.id, value } }).then((reply) => this.result(reply));
    this.editing = '';
  }

  /** Invokes a method on the picked object. Why: an API block's Post. */
  private invoke(methodId: unknown, methodArguments: unknown): void {
    this.post({ invoke: { href: this.href, oid: this.oid, methodId, arguments: methodArguments } }).then((reply) => this.result(reply));
  }

  /** Shows a command's result (OK or the error), then polls. Why: the user sees if a Set or Post worked. */
  private result(reply: any): void {
    const result = reply?.result;
    const message = reply?.error ?? (result && result.status !== 200 ? `${result.status} ${result.errorMessage ?? ''}` : '');
    this.message = { text: message || 'OK', bad: !!message };
    this.key = '';
    this.poll();
  }

  /** Opens a device in the browser ('' closes it). Why: a click on a row. */
  private open(href: string): void {
    this.href = href;
    this.oid = 1;
    this.message = { text: '', bad: false };
    this.editing = '';
    this.key = '';
    this.poll();
  }

  /** Gives N9014 modules of rows, 8 rows to a module (the rack lays them out). Why: the MODULES and HEARD racks. */
  private rackModules(label: string, rows: string[], empty: string): string {
    const chunks: string[][] = [];
    for (let rowIndex = 0; rowIndex < Math.max(1, rows.length); rowIndex += 8) chunks.push(rows.slice(rowIndex, rowIndex + 8));
    return chunks.map((chunk, chunkIndex) => `<div class="dv-m498">
      <div class="dv-m498-top"><span>WBS</span><i class="dv-screw"></i><span>N9014</span></div><div class="wbs-mod-does">IS-12 ${label}${chunks.length > 1 ? ` ${chunkIndex + 1}` : ''}</div>
      <div class="dv-m498-body">${chunk.length ? chunk.join('') : `<div class="dv-empty">${empty}</div>`}</div>
      <i class="dv-screw dv-screw-bottom"></i>
    </div>`).join('');
  }

  /** Writes the state into the face, only when it changed. Why: each poll and action calls it. */
  private render(): void {
    const mode = this.element.querySelector<HTMLElement>('[data-is12-mode]')!;
    if (this.online === false) {
      mode.textContent = 'NO TAP';
      this.element.querySelectorAll<HTMLElement>('[data-is12-list]').forEach((list) => { list.innerHTML = ''; });
      return;
    }
    const data = this.data;
    if (!data) return;
    // A value or a POST body that the user types stays: no poll draws over it.
    const at = document.activeElement;
    if (this.key && at?.matches('input, textarea') && at.closest('[data-is12-props]')) return;
    const transmit = data.transmit ?? {}, receive = data.receive ?? {}, open = receive.open;
    const key = JSON.stringify([transmit.advertise, transmit.control, transmit.registration, transmit.port, transmit.devices?.map((device: any) => [device.module, device.sessions?.length, device.blocks?.length]),
      receive.endpoints?.map((endpoint: any) => endpoint.href), receive.manual, this.href, this.oid, this.editing, open?.state, open?.notifications, open?.objects?.length,
      JSON.stringify(this.pickedObject()?.props?.map((property: any) => property.value))]);
    if (key === this.key) return;
    this.key = key;

    this.element.querySelectorAll<HTMLElement>('[data-is12]').forEach((button) => {
      const on = !!transmit[button.dataset.is12!];
      button.classList.toggle('dv-on', on);
      button.classList.toggle('is12-warn', on && button.dataset.is12 === 'control');
      button.setAttribute('aria-pressed', String(on));
    });
    const registration = transmit.registration ?? {};
    mode.textContent = !transmit.port ? 'PORT TAKEN' : !transmit.advertise ? `OFF · :${transmit.port}` : data.dry_run ? `DRY RUN · :${transmit.port}`
      : registration.mode === 'registered' ? `REGISTERED · :${transmit.port}` : registration.mode === 'peer-to-peer' ? `PEER TO PEER · :${transmit.port}` : `STARTING · :${transmit.port}`;
    mode.title = registration.registry ?? transmit.node ?? '';

    const openClass = (href: string) => (this.href === href ? ' dv-open' : '');
    const KEY = '<span class="dv-sq" aria-hidden="true"></span>';
    const mine = (transmit.devices ?? []).map((device: any) => {
      const sessionCount = device.sessions?.length ?? 0;
      const sub = `${device.blocks?.length ?? 0} API${sessionCount ? ` · ${sessionCount} ctl` : ''}`;
      return `<div class="dv-row${openClass(device.href)}${sessionCount ? ' dv-live' : ''}" data-is12-open="${escapeHtml(device.href)}" title="${escapeHtml(device.href)}"><span class="dv-strip">
        <span class="dv-name">${escapeHtml(String(device.module).toUpperCase())}</span><span class="dv-sub">${escapeHtml(sub)}</span></span>${KEY}</div>`;
    });
    this.element.querySelector('[data-is12-list="mine"]')!.innerHTML = this.rackModules('MODULES', mine, 'No modules');
    const manual = new Set(receive.manual ?? []);
    const heard = (receive.endpoints ?? []).filter((endpoint: any) => !endpoint.mine).map((endpoint: any) => {
      const removeButton = manual.has(endpoint.href) ? `<button type="button" class="dv-x" data-is12-rm="${escapeHtml(endpoint.href)}" aria-label="Forget ${escapeHtml(endpoint.label)}">×</button>` : '';
      return `<div class="dv-row${openClass(endpoint.href)}${open?.href === endpoint.href && open?.state === 'live' ? ' dv-live' : ''}" data-is12-open="${escapeHtml(endpoint.href)}" title="${escapeHtml(endpoint.href)}"><span class="dv-strip">
        <span class="dv-name">${escapeHtml(endpoint.label)}</span>${removeButton}<span class="dv-sub">${escapeHtml(endpoint.node)}</span></span>${KEY}</div>`;
    });
    this.element.querySelector('[data-is12-list="heard"]')!.innerHTML = this.rackModules('HEARD', heard, 'Listening…');

    // The open device.
    const title = this.element.querySelector<HTMLElement>('[data-is12-title]')!;
    // A foot title in two halves keeps its text in data-does (src/modules/foot-title.ts): write it again as one.
    const setTitle = (text: string) => { if ((title.dataset.does ?? title.textContent) !== text) { title.classList.remove('does-split'); title.dataset.does = text; title.textContent = text; } };
    if (!this.href) {
      setTitle('IS-12 DEVICE');
      this.element.querySelector('[data-is12-tree]')!.innerHTML = '<div class="is12-hint">Click a module or a device heard: its blocks, live</div>';
      this.element.querySelector('[data-is12-props]')!.innerHTML = '';
      return;
    }
    // Its name; the state only while it is not live.
    const label = String((receive.endpoints ?? []).find((endpoint: any) => endpoint.href === this.href)?.label ?? this.href).split(' · ')[0];
    const state = open?.state ?? 'connecting';
    setTitle(`IS-12 ${state === 'live' ? label : `${label} · ${state.toUpperCase()}`}`);
    const objects: any[] = open?.objects ?? [];
    this.element.querySelector('[data-is12-tree]')!.innerHTML = open?.error ? `<div class="dv-err">${escapeHtml(open.error)}</div>`
      : objects.map((object) => `<div class="is12-obj${object.oid === this.oid ? ' is12-on' : ''}" data-is12-oid="${object.oid}" style="--is12-depth:${object.depth}" title="${escapeHtml(object.path.join('.'))} · oid ${object.oid}">
          <span class="is12-role">${escapeHtml(object.role)}</span><span class="is12-class">${escapeHtml(object.className ?? '')}</span></div>`).join('');
    const picked = this.pickedObject();
    if (!picked) { this.element.querySelector('[data-is12-props]')!.innerHTML = ''; return; }
    const propertyRows = (picked.props ?? []).map((property: any) => {
      const propertyKey = idKey(property.id), canSet = property.readOnly === false;
      const valueHtml = property.status !== 200 ? `<b class="dv-err">${escapeHtml(property.status)} ${escapeHtml(property.error ?? '')}</b>`
        : this.editing === propertyKey ? `<input class="is12-edit" value="${escapeHtml(typeof property.value === 'string' ? property.value : property.value === null ? '' : JSON.stringify(property.value))}" aria-label="${escapeHtml(property.name)}">`
        : `<span class="is12-val">${escapeHtml(show(property.value))}</span>`;
      return `<div class="is12-prop${canSet ? ' is12-rw' : ''}"${canSet ? ` data-is12-set="${propertyKey}"` : ''} title="${escapeHtml(`${propertyKey} ${property.typeName ?? 'any'}${property.sequence ? '[]' : ''}${canSet ? ' · click to set' : ' · read only'}`)}">
        <span class="is12-pname">${escapeHtml(property.name)}</span>${valueHtml}</div>`;
    }).join('');
    // An API block takes a POST (its Post method, 3m1),
    // only where the path takes a POST (its methods property tells).
    const methods = (picked.props ?? []).find((property: any) => property.name === 'methods')?.value;
    const post = (picked.methods ?? []).some((method: any) => method.name === 'Post' && method.id?.level === 3 && method.id?.index === 1)
      && (!Array.isArray(methods) || methods.includes('POST'));
    const tools = post ? `<div class="dv-add"><textarea rows="2" spellcheck="false" data-is12-body placeholder="{ JSON body }" aria-label="POST body"></textarea>
        <div class="dv-add-row"><button type="button" class="wbs-key dv-btn" data-is12-act="post">POST</button></div></div>` : '';
    this.element.querySelector('[data-is12-props]')!.innerHTML = `<div class="is12-head">${escapeHtml(picked.path.join('.'))} · oid ${picked.oid}</div>${propertyRows}${tools}<div class="is12-msg${this.message.bad ? ' dv-bad' : ''}" data-is12-msg>${escapeHtml(this.message.text)}</div>`;
  }

  /** Tells what a control here is on the TAP, for the card that a resting pointer opens. Why: the API hover card. */
  private apiOf(hovered: Element): ApiTarget | null {
    if (!this.element.contains(hovered)) return null;
    const element = hovered as HTMLElement, dataset = element.dataset, data = this.data ?? {};
    const module = 'N9014 NMOS IS-12';
    const does = "The TAP's modules as NMOS IS-12 devices, and an IS-12 controller for the devices out there";
    if (dataset.is12) {
      const on = !!data.transmit?.[dataset.is12];
      return { module, does, control: dataset.is12.toUpperCase(), value: on ? 'on' : 'off', range: 'true | false', method: 'POST', path: '/api/is12', body: { [dataset.is12]: !on }, read: `/api/is12 → transmit.${dataset.is12}` };
    }
    if (dataset.is12Open !== undefined) {
      return { module, does, control: element.querySelector('.dv-name')?.textContent ?? '', value: dataset.is12Open, method: 'GET', path: `/api/is12?open=${dataset.is12Open}`, read: '/api/is12 → receive.open' };
    }
    if (dataset.is12Set) {
      return { module, does, control: dataset.is12Set, value: element.querySelector('.is12-val')?.textContent ?? '', method: 'POST', path: '/api/is12',
        body: { set: { href: this.href, oid: this.oid, id: { level: +dataset.is12Set.split('p')[0], index: +dataset.is12Set.split('p')[1] }, value: '…' } }, read: '/api/is12 → receive.open.objects[].props' };
    }
    return null;
  }
}
