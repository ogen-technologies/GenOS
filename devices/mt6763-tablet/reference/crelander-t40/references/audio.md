# Audio : jack, haut-parleurs et gain casque

## État prouvé

Le jack matériel et AudioPolicy fonctionnent : `ACCDET=0094`,
`Headphone Plugged In=On` et `STREAM_MUSIC` est routé vers
`AUDIO_DEVICE_OUT_WIRED_HEADSET`. Le retrait du jack rebascule normalement vers
les haut-parleurs.

Le double son casque/haut-parleurs disparaît après un reset runtime contrôlé de
`Ext_Speaker_Amp_Switch` (`On`, puis `Off`). Le défaut ayant été reproduit
après un nouveau démarrage le 11 août 2026, le daemon validé effectue désormais
ce reset à chaque insertion du jack puis maintient ce contrôle à `Off` tant que
le jack reste branché. Il cesse toute action sur ce contrôle au retrait.

Le gain analogique stock des deux canaux est `+2 dB`. Le volume Android agit
numériquement sur sa plage. Le helper natif validé impose `+6 dB` uniquement
quand le jack et les amplificateurs gauche/droite sont actifs :

- `Headset_PGAL_GAIN=6Db` ;
- `Headset_PGAR_GAIN=6Db` ;
- polling tinyalsa natif toutes les 100 ms ;
- extinction surveillée de `Ext_Speaker_Amp_Switch` uniquement jack branché ;
- protection Android de volume sûr conservée (`SAFE=3`) ;
- arrêt avec jack branché : restauration exacte à `+2 dB`.

## Procédure

```sh
"$SKILL_DIR/scripts/t40-agent-helper.sh" audio-status
"$SKILL_DIR/scripts/t40-agent-helper.sh" audio-install  # si absent/différent
"$SKILL_DIR/scripts/t40-agent-helper.sh" audio-start
```

Le bundle canonique `assets/t40-bundle/audio/runtime/tablet` s'installe
uniquement sous `/data/local/tmp/t40-audio`. Le binaire ARM64 Android 28 charge
dynamiquement `/system/lib64/libtinyalsa.so` et ne modifie ni vendor, ni NVRAM,
ni partition.

Pour revenir au gain stock :

```sh
"$SKILL_DIR/scripts/t40-agent-helper.sh" audio-stop
```

## Diagnostic

Vérifier ensemble :

```sh
tinymix 'Headphone Plugged In'
tinymix 'Audio_Amp_L_Switch'
tinymix 'Audio_Amp_R_Switch'
tinymix 'Ext_Speaker_Amp_Switch'
tinymix 'Headset_PGAL_GAIN'
tinymix 'Headset_PGAR_GAIN'
dumpsys audio
```

Ne pas conclure à un problème de pilote sur la seule impression de volume
faible. Distinguer routage, index numérique Android, gain analogique et limite
de sécurité.

Après un reboot Android, attendre la fin de `phh_on_boot`, puis exécuter
`persistence-verify`. Si le daemon reste absent, utiliser `audio-start` comme
fallback et diagnostiquer le hook ou le bundle; ne jamais se fier à un ancien
PID file.

## Validation et santé auditive

Exiger jack seul audible lorsque branché, haut-parleurs seuls après retrait,
canaux gauche/droite symétriques, daemon `PPid: 1`, SELinux Enforcing et
rollback à `+2 dB`. `+6 dB` représente quatre décibels au-dessus du réglage
analogique stock ; prévenir l'utilisateur du risque auditif et ne jamais
désactiver automatiquement la protection Android.
