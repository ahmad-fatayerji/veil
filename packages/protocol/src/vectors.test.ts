import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { format } from 'prettier';
import { expect, it } from 'vitest';
import { encodePeerCode, type PeerCode } from './peer';
import {
  encodeShareLink,
  establishLink,
  shareAdmission,
  signHandshake,
  verifyHandshake,
  type ShareHandshake,
  type ShareInvitation,
} from './sharing';
import { decryptShortInvitation, encryptShortInvitation, shortLinkKeys } from './short-invitation';
import {
  base64,
  encodeServerInvitation,
  invitationKeys,
  sha256,
  SignalCipher,
  type ServerInvitation,
} from './signaling';

const destination = new URL('../../../crates/veil-protocol/tests/vectors.json', import.meta.url);
const server = 'https://veil.example';
const expiresAt = 1_800_000_000_000;
const invitations: ServerInvitation[] = [1, 2, 3].map((id) => ({
  version: 2,
  server,
  sessionId: '12'.repeat(16),
  inviteId: id.toString(16).padStart(2, '0').repeat(16),
  secret: '34'.repeat(32),
  hostClientId: 7,
  expiresAt,
}));

async function keys(algorithm: 'ECDSA' | 'ECDH') {
  const pair = await crypto.subtle.generateKey(
    { name: algorithm, namedCurve: 'P-256' },
    true,
    algorithm === 'ECDSA' ? ['sign', 'verify'] : ['deriveBits'],
  );
  return {
    privateKey: pair.privateKey,
    publicKey: base64(new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey))),
  };
}

async function inputs() {
  const signing = await keys('ECDSA');
  const host = await keys('ECDH');
  const guest = await keys('ECDH');
  const group: ShareInvitation = {
    version: 4,
    server,
    sessionId: invitations[0].sessionId,
    groupId: '56'.repeat(16),
    secret: '78'.repeat(32),
    hostClientId: 7,
    hostPublic: signing.publicKey,
  };
  const handshake: ShareHandshake = {
    version: 1,
    sessionId: group.sessionId,
    groupId: group.groupId,
    inviteId: invitations[0].inviteId,
    hostClientId: group.hostClientId,
    guestClientId: 9,
    guestPublic: guest.publicKey,
    hostExchange: host.publicKey,
  };
  return { signing, host, guest, group, handshake };
}

async function stable(group: ShareInvitation) {
  const invitationVectors = await Promise.all(
    invitations.map(async (invitation) => ({
      invitation,
      admission: (await invitationKeys(invitation)).admission,
      encoded: encodeServerInvitation(invitation),
    })),
  );
  const shortLinks = await Promise.all(
    [0, 1].map(async (byte) => {
      const code = base64(new Uint8Array(16).fill(byte))
        .replaceAll('+', '-')
        .replaceAll('/', '_')
        .replace(/=+$/, '');
      const link = { code, server };
      const { reference, lookup } = await shortLinkKeys(link);
      return { link, reference, lookup, lookupHash: await sha256(lookup) };
    }),
  );
  const peer: PeerCode = {
    version: 1,
    kind: 'offer',
    sessionId: invitations[0].sessionId,
    connectionId: '9a'.repeat(16),
    invite: 'bc'.repeat(32),
    clientId: 7,
    expiresAt,
    sdp: [
      'v=0',
      'm=application 9 UDP/DTLS/SCTP webrtc-datachannel',
      'a=fingerprint:sha-256 ' + Array.from({ length: 32 }, () => 'AA').join(':'),
      'a=sctp-port:5000',
      '',
    ].join('\r\n'),
  };
  return {
    invitationVectors,
    shortLinks,
    shareLink: encodeShareLink(group),
    shareAdmission: await shareAdmission(group),
    peer: { input: peer, encoded: encodePeerCode(peer) },
  };
}

async function generate() {
  const { signing, host, guest, group, handshake } = await inputs();
  const fixed = await stable(group);
  const sealed = await Promise.all(
    (['host', 'guest'] as const).map(async (role) => {
      const cipher = new SignalCipher(invitations[0], await invitationKeys(invitations[0]));
      const messages = [];
      for (let index = 0; index < 3; index++) {
        const payload = { kind: 'test', index, text: 'Veil fixture' };
        messages.push({ payload, envelope: await cipher.seal(role, 2, payload) });
      }
      return { invitation: invitations[0], role, messages };
    }),
  );
  const encrypted = await encryptShortInvitation(group, fixed.shortLinks[0].link.code);
  const link = await establishLink(group, handshake, host.privateKey, guest.publicKey);
  return {
    ...fixed,
    group,
    handshake,
    sealed,
    encrypted,
    signature: await signHandshake(signing.privateKey, handshake),
    exchange: {
      host: await crypto.subtle.exportKey('jwk', host.privateKey),
      guest: await crypto.subtle.exportKey('jwk', guest.privateKey),
      secret: link.invite.secret,
      admission: link.keys.admission,
    },
  };
}

it('captures TypeScript protocol interoperability vectors', async () => {
  if (process.env.VEIL_WRITE_VECTORS === '1') {
    await mkdir(new URL('.', destination), { recursive: true });
    await writeFile(
      destination,
      await format(JSON.stringify(await generate()), { parser: 'json' }),
    );
  }
  const fixture = JSON.parse(await readFile(destination, 'utf8')) as Awaited<
    ReturnType<typeof generate>
  >;
  expect(fixture).toMatchObject(await stable(fixture.group));
  for (const { invitation, role, messages } of fixture.sealed) {
    const cipher = new SignalCipher(invitation, await invitationKeys(invitation));
    for (const { payload, envelope } of messages) {
      expect(await cipher.open(envelope, role)).toEqual(payload);
    }
  }
  const { record } = fixture.encrypted;
  expect(await decryptShortInvitation(fixture.shortLinks[0].link, record)).toEqual(fixture.group);
  await verifyHandshake(fixture.group, fixture.handshake, fixture.signature);
  for (const side of ['host', 'guest'] as const) {
    const privateKey = await crypto.subtle.importKey(
      'jwk',
      fixture.exchange[side],
      { name: 'ECDH', namedCurve: 'P-256' },
      false,
      ['deriveBits'],
    );
    const remote = side === 'host' ? fixture.handshake.guestPublic : fixture.handshake.hostExchange;
    const link = await establishLink(fixture.group, fixture.handshake, privateKey, remote);
    expect(link.invite.secret).toBe(fixture.exchange.secret);
    expect(link.keys.admission).toBe(fixture.exchange.admission);
  }
});
