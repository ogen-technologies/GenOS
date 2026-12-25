# Journal technique — audio CRELANDER T40

## 2026-08-10 — diagnostic jack et gain casque

- Le jack est correctement détecté : `ACCDET=0094`, `Headphone Plugged In=On`.
- AudioPolicy route `STREAM_MUSIC` vers `AUDIO_DEVICE_OUT_WIRED_HEADSET`.
- Le double son casque/haut-parleurs a disparu après un reset contrôlé de
  `Ext_Speaker_Amp_Switch` (`On`, puis `Off`).
- Le gain casque stock reste à `+2 dB` aussi bien à `5/15` qu'à `15/15`; le
  réglage de volume est donc numérique sur cette plage.
- Un essai symétrique à `+4 dB` a réussi, puis le gain stock a été restauré.
- Choix retenu : daemon natif limité à `+4 dB`, protection Android conservée,
  aucune écriture dans vendor, NVRAM ou les partitions.

## 2026-08-10 — implantation et validation

- Binaire ARM64 PIE Android 28, dépendances limitées à `libc` et `libdl`.
- Accès tinyalsa par chargement dynamique de `/system/lib64/libtinyalsa.so`.
- Polling natif toutes les 250 ms, sans commandes shell répétées.
- Installation validée sous `/data/local/tmp/t40-audio` avec empreintes exactes.
- Daemon détaché d'ADB avec `PPid: 1`; SELinux est resté `Enforcing`.
- Arrêt validé : restauration symétrique gauche/droite de `+4 dB` à `+2 dB`.
- Redémarrage du daemon validé : retour automatique des deux canaux à `+4 dB`
  lorsque le jack et les amplificateurs casque sont actifs.

## 2026-08-10 — relèvement demandé à +6 dB

- Après redémarrage Android, le PID conservé était obsolète et le daemon
  n'était plus actif; les deux canaux étaient revenus au gain stock `+2 dB`.
- Nouvelle cible demandée : `+6 dB` symétrique, index tinyalsa `2` pour
  `Headset_PGAL_GAIN` et `Headset_PGAR_GAIN`.
- Le retour sûr à l'arrêt reste fixé à la valeur stock `+2 dB`.
- La protection de volume sûr Android reste active et SELinux reste
  `Enforcing`.
- Installation du nouveau binaire validée par SHA-256 sous
  `/data/local/tmp/t40-audio`.
- Application validée : les deux canaux indiquent `>6Db`, jack et
  amplificateurs actifs, daemon détaché avec `PPid: 1`.
- Cycle de sécurité validé : arrêt à `+2 dB`, puis redémarrage du daemon à
  `+6 dB`; état de protection Android `SAFE=3`.

## 2026-08-11 — récidive du double routage après reboot

- Après redémarrage Android, le bridge caméra et le daemon audio n'étaient plus
  actifs, conformément à leur ancien fonctionnement uniquement runtime.
- Pendant une lecture au casque, le HAL a réactivé
  `Ext_Speaker_Amp_Switch` après un reset ponctuel; le contrôle affichait
  effectivement `On`, ce qui explique le retour du son sur les haut-parleurs.
- Le daemon surveille maintenant ce contrôle toutes les 100 ms. À l'insertion
  du jack, il effectue le reset prouvé `On` puis `Off`; tant que le jack reste
  détecté, toute réactivation du haut-parleur est ramenée à `Off`.
- Au retrait du jack, le daemon ne touche plus au haut-parleur et laisse le HAL
  MediaTek rétablir le routage normal.
- Test runtime : huit lectures consécutives du contrôle sont restées sur
  `Ext_Speaker_Amp_Switch: >Off On`, avec daemon détaché (`PPid: 1`) et
  SELinux `Enforcing`.
- Le helper global a aussi été corrigé pour que l'absence normale des PID après
  reboot ne fasse plus quitter prématurément l'action `post-boot`.
