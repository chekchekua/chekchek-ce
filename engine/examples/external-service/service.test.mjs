import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { test } from 'node:test';

import { action, eventReader, server, signed } from './service.mjs';

const SECRET = 'whs_example';
const sign = (time, body, secret = SECRET) =>
  `v1=${createHmac('sha256', secret).update(`${time}.${body}`).digest('hex')}`;

test('a signature is checked against the body, the time and the secret', () => {
  const [time, body] = ['1000', '{"kind":"EVENTS"}'];
  assert.ok(signed(SECRET, time, sign(time, body), body, 1100));
  assert.ok(!signed(SECRET, time, sign(time, body), `${body} `, 1100), 'another body');
  assert.ok(!signed(SECRET, '1001', sign(time, body), body, 1100), 'another time');
  assert.ok(!signed(SECRET, time, sign(time, body, 'whs_other'), body, 1100), 'another secret');
  assert.ok(!signed(SECRET, time, sign(time, body), body, 1301), 'an old request');
  assert.ok(!signed(SECRET, undefined, undefined, body, 1100), 'no headers');
});

// The same vector is in the tests of the program (`server/src/webhooks/door.rs`).
test('the signature is the one of the program', () => {
  const signature = 'v1=0c933f20654032677bbbb5180d21124eea68c6379dfd792fcb07f03f65da0dac';
  assert.ok(signed('whs_1', '1798000000', signature, '{"seq":7}', 1798000000));
});

test('the button answers with values for the form', () => {
  const doc = { type: 'trade.sales_invoice', header: { 'ext.crm.dealId': '17' } };
  assert.deepEqual(action({ action: 'refresh', doc }).patch, {
    header: { 'ext.crm.stage': 'WON' },
  });
  assert.equal(action({ action: 'refresh', doc: { header: {} } }).patch, undefined);
});

test('an event sent again is handled once', () => {
  const seen = [];
  const read = eventReader((r) => seen.push(r.cursor));
  const event = { kind: 'POSTED' };
  read({ events: [{ cursor: 'a:1', event }, { cursor: 'a:2', event }] });
  read({ events: [{ cursor: 'a:2', event }, { cursor: 'a:3', event }] });
  // A restored database counts from the beginning.
  read({ events: [{ cursor: 'b:1', event }] });
  assert.deepEqual(seen, ['a:1', 'a:2', 'a:3', 'b:1']);
});

test('the server refuses an unsigned request and answers a signed one', async (t) => {
  const http = server(SECRET);
  await new Promise((done) => http.listen(0, '127.0.0.1', done));
  t.after(() => http.close());
  const url = `http://127.0.0.1:${http.address().port}/`;
  const body = JSON.stringify({
    kind: 'ACTION',
    service: 'crm',
    action: 'refresh',
    doc: { header: { 'ext.crm.dealId': '17' } },
  });
  assert.equal((await fetch(url, { method: 'POST', body })).status, 401);
  const time = String(Math.floor(Date.now() / 1000));
  const answer = await fetch(url, {
    method: 'POST',
    body,
    headers: { 'x-chekchek-timestamp': time, 'x-chekchek-signature': sign(time, body) },
  });
  assert.equal(answer.status, 200);
  assert.equal((await answer.json()).patch.header['ext.crm.stage'], 'WON');

  // The trial message of the administrator: the text of the answer is shown to him.
  const trial = JSON.stringify({ kind: 'CHECK', service: 'crm' });
  const tried = await fetch(url, {
    method: 'POST',
    body: trial,
    headers: { 'x-chekchek-timestamp': time, 'x-chekchek-signature': sign(time, trial) },
  });
  assert.equal(tried.status, 200);
  assert.ok((await tried.json()).message);
});
