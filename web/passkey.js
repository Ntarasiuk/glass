// Passkeys for links made with `glass link --passkey`: the host asks this browser to create
// one when the link is opened, then to sign a fresh challenge every time it signs in. Also
// for unlocking a Mac (unlock.js).

const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const unb64 = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));

/**
 * Answers a host `passkey` message; `{ mode: 'error' }` if the browser declines.
 * `credentials`: any of these would do. `prf`: also get the passkey's own secret for these
 * bytes, always the same (`secret`; not every passkey has one, and some only in `get`).
 */
export async function answerPasskey({ mode, challenge, user, credential, credentials = [credential], uv = false, prf }) {
  // The host may require Face ID / Touch ID / a PIN (device posture), not just a tap.
  const userVerification = uv ? 'required' : 'preferred';
  const extensions = prf && { prf: { eval: { first: prf } } };
  const secret = (cred) => {
    const made = cred.getClientExtensionResults().prf?.results?.first;
    return made && { secret: b64(made) };
  };
  try {
    if (mode === 'create') {
      const cred = await navigator.credentials.create({
        publicKey: {
          challenge: unb64(challenge),
          rp: { name: 'Glass' },
          user: { id: crypto.getRandomValues(new Uint8Array(16)), name: user, displayName: user },
          pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
          authenticatorSelection: { residentKey: prf ? 'required' : 'preferred', userVerification },
          timeout: 120_000,
          extensions,
        },
      });
      return {
        mode,
        id: cred.id,
        client_data: b64(cred.response.clientDataJSON),
        public_key: b64(cred.response.getPublicKey()),
        algorithm: cred.response.getPublicKeyAlgorithm(),
        ...secret(cred),
      };
    }
    const cred = await navigator.credentials.get({
      publicKey: {
        challenge: unb64(challenge),
        allowCredentials: credentials.map((id) => ({ type: 'public-key', id: unb64(id) })),
        userVerification,
        timeout: 120_000,
        extensions,
      },
    });
    return {
      mode,
      id: cred.id,
      client_data: b64(cred.response.clientDataJSON),
      authenticator_data: b64(cred.response.authenticatorData),
      signature: b64(cred.response.signature),
      ...secret(cred),
    };
  } catch (e) {
    return { mode: 'error', error: `${e.name ?? 'Error'}: ${e.message ?? e}` };
  }
}
