// An external service for chekchek in one file, without dependencies (Node 20 or newer).
//
// It keeps the number and the stage of a deal of a CRM in the sales invoices:
//   * on start it declares its fields and its button (`ext.define`);
//   * it answers the button «Оновити з CRM» with values for the form;
//   * it takes the events of the books and drops the repeated ones.
//
// The administrator connects it once, in «Адміністрування → Під'єднані сервіси» (or by the API with
// the right «Користувачі й ролі»):
//   ext.service.create {"code":"crm","name":"CRM","roles":["accountant"]}  -> token
//   webhook.set {"service":"crm","url":"https://crm.example.com/"}         -> secret
// Both are shown once. Then:
//   CHEKCHEK_URL=http://127.0.0.1:17380/rpc CHEKCHEK_TOKEN=... WEBHOOK_SECRET=... PORT=8080 \
//     node service.mjs
// The program calls only public https addresses, so a reverse proxy or a tunnel with a
// certificate stands in front of the port.

import { createHmac, timingSafeEqual } from 'node:crypto';
import { createServer } from 'node:http';
import { pathToFileURL } from 'node:url';

const SERVICE = 'crm';
// A request older or newer than this many seconds is a replay or a wrong clock.
const WINDOW = 300;
const MAX_BODY = 4 * 1024 * 1024;

// What the service adds to a sales invoice. The books never read these fields.
export const DEFINITION = {
  fields: [
    { code: 'dealId', label: 'Номер угоди', kind: { type: 'STRING' } },
    {
      code: 'stage',
      label: 'Етап угоди',
      kind: {
        type: 'ENUM',
        values: [
          { code: 'NEW', label: 'Нова' },
          { code: 'WON', label: 'Виграно' },
        ],
      },
    },
  ],
  actions: [{ code: 'refresh', label: 'Оновити з CRM' }],
};

// Whether `signature` is HMAC-SHA256 of «time.body» with the secret and the time is recent.
// `body` is the bytes as they came: parsed and written again, they may differ.
export function signed(secret, timestamp, signature, body, now = Date.now() / 1000) {
  if (!/^\d+$/.test(timestamp ?? '') || Math.abs(now - Number(timestamp)) > WINDOW) return false;
  const expected = Buffer.from(
    `v1=${createHmac('sha256', secret).update(`${timestamp}.`).update(body).digest('hex')}`,
  );
  const given = Buffer.from(signature ?? '');
  return given.length === expected.length && timingSafeEqual(given, expected);
}

// The deals of the CRM: here a table in memory.
const deals = new Map([['17', { stage: 'WON' }]]);

// The answer to a button: values for the form, a message, or the draft of a document.
// The program writes nothing until the user saves.
export function action({ action: code, doc }) {
  if (code !== 'refresh') return { message: `Невідома дія «${code}»` };
  const id = doc.header?.[`ext.${SERVICE}.dealId`];
  const deal = deals.get(id);
  if (!deal) return { message: 'Угоду з таким номером у CRM не знайдено' };
  return {
    message: `Угода ${id}: дані оновлено`,
    patch: { header: { [`ext.${SERVICE}.stage`]: deal.stage } },
  };
}

// Handles each event once: a delivery is repeated until it is answered with 2xx, and `cursor` is
// the same in every repetition. A real service keeps the last cursor in its database, in the
// transaction of its own change.
export function eventReader(handle) {
  let generation = '';
  let last = -1;
  return ({ events }) => {
    for (const record of events) {
      const at = record.cursor.lastIndexOf(':');
      const [base, seq] = [record.cursor.slice(0, at), Number(record.cursor.slice(at + 1))];
      // Another generation: the books were restored or reset, the numbers start again.
      if (base === generation && seq <= last) continue;
      handle(record);
      generation = base;
      last = seq;
    }
  };
}

function onEvent({ event }) {
  // RESYNC: some events are missing, read everything the service keeps again.
  // A kind this version does not know is skipped.
  if (event.kind === 'RESYNC') console.log('read the documents again');
  if (event.kind === 'POSTED') console.log(`posted: ${event.type} ${event.doc}`);
}

async function rpc(url, token, method, params) {
  const answer = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
  });
  const { result, error } = await answer.json();
  if (error) throw new Error(`${method}: ${error.code} ${error.message}`);
  return result;
}

async function read(request) {
  const chunks = [];
  let size = 0;
  for await (const chunk of request) {
    size += chunk.length;
    if (size > MAX_BODY) return null;
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

// The HTTP side: only signed requests get past the first lines.
export function server(secret, onEvents = eventReader(onEvent)) {
  return createServer(async (request, response) => {
    const send = (status, body) =>
      response.writeHead(status, { 'content-type': 'application/json' }).end(
        body === undefined ? '' : JSON.stringify(body),
      );
    try {
      const body = await read(request);
      if (body === null) return send(413);
      const { 'x-chekchek-timestamp': time, 'x-chekchek-signature': signature } = request.headers;
      if (!signed(secret, time, signature, body)) return send(401);
      const message = JSON.parse(body.toString('utf8'));
      if (message.kind === 'ACTION') return send(200, action(message));
      if (message.kind === 'EVENTS') onEvents(message);
      // The administrator pressed «Надіслати пробне повідомлення»: the text is shown to him.
      if (message.kind === 'CHECK') return send(200, { message: 'CRM на зв\'язку' });
      // 2xx confirms the events. An unknown kind is confirmed too: a later version sent it.
      return send(200);
    } catch (error) {
      console.error(error);
      // The program sends the events again after a pause.
      return send(500);
    }
  });
}

async function main() {
  const { CHEKCHEK_URL, CHEKCHEK_TOKEN, WEBHOOK_SECRET, PORT = '8080' } = process.env;
  if (!CHEKCHEK_URL || !CHEKCHEK_TOKEN || !WEBHOOK_SECRET) {
    throw new Error('Set CHEKCHEK_URL, CHEKCHEK_TOKEN and WEBHOOK_SECRET');
  }
  // The same declaration again changes nothing, so it is sent on every start.
  await rpc(CHEKCHEK_URL, CHEKCHEK_TOKEN, 'ext.define', {
    targetKind: 'DOCUMENT',
    target: 'trade.sales_invoice',
    definition: DEFINITION,
  });
  server(WEBHOOK_SECRET).listen(Number(PORT), '127.0.0.1', () => console.log(`port ${PORT}`));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
