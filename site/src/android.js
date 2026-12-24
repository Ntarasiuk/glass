// Which Android app is Glass: by its package name and the SHA-256 of the certificate it's
// signed with (`keytool -list -v`). Passkeys made here work in that app and no other.
// (Published on Google Play, its signing certificate there goes here too.)

const PACKAGE = 'dev.glassdesk.app';
const CERTS = ['99:78:DB:AE:41:50:8C:C7:15:D7:7D:84:24:14:47:85:C9:0C:85:48:6E:ED:C4:7C:EE:7E:3A:EA:84:BB:E7:EF'];

/** Your own build with your own site: its certificates in ANDROID_CERTS, separated by spaces. */
const certs = (env) => (env.ANDROID_CERTS ? env.ANDROID_CERTS.split(/[\s,]+/).filter(Boolean) : CERTS);

/** What a passkey's answer names as its origin when that app asked, rather than a web page. */
export function androidOrigins(env) {
  return certs(env).map((c) => {
    const bytes = c.split(':').map((h) => parseInt(h, 16));
    return `android:apk-key-hash:${btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')}`;
  });
}

/** /.well-known/assetlinks.json: that app may use this site's passkeys and open its links. */
export function assetLinks(env) {
  return [{
    relation: ['delegate_permission/common.get_login_creds', 'delegate_permission/common.handle_all_urls'],
    target: { namespace: 'android_app', package_name: PACKAGE, sha256_cert_fingerprints: certs(env) },
  }];
}
