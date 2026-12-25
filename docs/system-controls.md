# Verrouillage et alimentation

## Accès à l’interface

Le haut du centre de contrôle contient un cadenas et un bouton d’alimentation.
Le cadenas verrouille immédiatement la session ; l’autre ouvre le menu système.
Un bouton d’alimentation est également accessible sur l’écran verrouillé et
pendant la première configuration. Les actions restent disponibles sans compte.

**Paramètres → Verrouillage et récupération** réunit le verrouillage immédiat,
le code et la récupération existants, le délai automatique et l’alimentation.
Le délai parcourt 30 secondes, 1 minute, 2 minutes et 5 minutes ; la valeur par
défaut est 2 minutes. Une interaction en cours empêche le déclenchement au milieu
d’un geste. Les réglages du profil sont enregistrés dans la configuration
authentifiée Gen-Cypher ; une session de développement sans disque reste temporaire.

Dans QEMU, **F12 court** met l’affichage en veille ou réveille l’écran public.
**F12 maintenu 700 ms** ouvre le menu. La console de développement propose
`ui power` et `ui power-menu`. Deux appuis rapprochés sur l’affichage en veille
permettent aussi le réveil si le pilote tactile continue de fournir des contacts.
Le réveil ne déverrouille jamais le coffre. Pendant la première installation,
il reprend la configuration sans demander un code qui n’a pas encore été créé.

L’ouverture du menu ferme la session privée. Annuler laisse l’écran verrouillé.
Éteindre ou redémarrer nécessite une nouvelle confirmation ; un relâchement
provenant de l’ouverture du menu ne peut pas valider une action.

## Chaîne native

`gen-system::power` définit les demandes, capacités et erreurs communes.
`gen-hal::input::PowerButton` distingue l’appui court de l’appui maintenu sans
répétition. Chaque pilote fournit des événements neutres, et chaque BSP annonce
seulement les actions qu’il implémente. L’interface ne manipule aucun registre.

Le service superviseur révoque les applications, efface les secrets de session
et synchronise le stockage. Sa réponse porte l’identifiant de la demande ; une
réponse ancienne ou reçue après expiration ne peut pas armer une autre demande.
Une erreur de sauvegarde interdit le transfert matériel et laisse une session
verrouillée. Une demande en attente expire après 10 secondes.

Après acquittement et présentation de la vue publique de fermeture, le noyau
publie l’effacement des secrets au-delà des caches CPU puis appelle
`Platform::power`. Une action indisponible est désactivée. Un appel firmware
qui retourne est présenté comme une erreur ; il ne devient pas un redémarrage
de secours. QEMU utilise PSCI et autorise les véritables redémarrages lors du
lancement interactif.

Les configurations chiffrées `OGSC` v1 restent lisibles avec le délai par défaut.
Les nouvelles écritures utilisent v2 et un délai borné ; le format du coffre et
les paramètres cryptographiques sont conservés.

La veille masque l’affichage et verrouille le coffre. Après la présentation
de la vue noire/publique, `DisplayDevice::set_power` transmet l’état lumineux
et la luminosité choisie au pilote. Le réveil présente d’abord le contenu public
avant de réactiver la lumière. Ce contrat est raccordé à la présentation CPU ;
un présentateur GPU asynchrone devra confirmer son propre changement de scanout
avant d’activer un contrôle lumineux matériel. Une capacité `native_brightness` remplace le
voile logiciel lorsqu’un contrôle matériel est disponible. La suspension
électrique du SoC et le réveil tactile basse consommation dépendent des pilotes
de chaque carte. Les procédures et preuves physiques restent dans le dossier
du périphérique concerné.

## Vérifications

```sh
source scripts/env.sh
python3 scripts/smoke_system_power.py --gic 2
python3 scripts/smoke_system_power.py --gic 3
python3 scripts/smoke_lock.py --gic 3 --secure
```

Ces essais utilisent QEMU et des données jetables. Ils contrôlent les événements
du bouton, les captures tactiles, la confirmation, l’arrêt réel de l’émulateur,
le nouveau démarrage du noyau et l’annulation d’un déverrouillage en cours.
Les tests Rust couvrent aussi les erreurs de synchronisation, les réponses
périmées, les délais, la compatibilité des réglages et les budgets de rendu GPU.
