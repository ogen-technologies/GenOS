# Vecteurs de protocole eSIM

Ces fichiers ont été construits séparément avec Python `base64`, `hashlib` et
`json`, à partir des structures ASN.1 de SGP.22 v2.2.2 et des encodages de la
référence AOSP EuiccPort. Les tests ne les produisent pas avec l'encodeur Rust.

- Transaction : `01`, hôte : `smdp.example`, EID du pair : seize octets `89`.
- Challenge carte : octets `00` à `0f` ; challenge serveur : seize octets `03`.
- TAC BCD : `12 34 56 78`, E-UTRAN release 15, matching ID `matching`.
- ICCID BCD : `98 10 32 54 76 98 10 32 54 f6`.
- Confirmation requise : `SHA256(SHA256("123456") || 01)`.
- BPP : initialisation, séquence 87, séquence 88, séquence 86 de 1 024 octets.
- Notification d'installation : séquence 1, même hôte ; suppression seulement
  après l'enveloppe ES9 `Executed-Success`.

Les signatures, certificats et charges chiffrées sont des octets opaques de
test. Le pair APDU scripté modélise les réponses du composant de confiance ;
ces vecteurs vérifient cadrage, corrélation, quotas et ordre des effets. Ils ne
prouvent ni vérification cryptographique, ni installation sur une vraie eUICC,
ni certification GSMA ou interopérabilité commerciale.

Références : [SGP.22 v2.2.2](https://www.gsma.com/esim/wp-content/uploads/2020/06/SGP.22-v2.2.2.pdf),
[AOSP EuiccPort](https://android.googlesource.com/platform/frameworks/opt/telephony/+/refs/heads/main/src/java/com/android/internal/telephony/uicc/euicc/EuiccPort.java),
[RFC 4648](https://www.rfc-editor.org/rfc/rfc4648).
