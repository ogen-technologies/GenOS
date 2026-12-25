# Profils graphiques

**Paramètres → Affichage et luminosité → Qualité graphique** propose trois choix. Maximum reste le
défaut pour les installations nouvelles et les préférences anciennes.

| Comportement | Maximum | Équilibré | Low |
| --- | --- | --- | --- |
| Navigation et gestes | Animés | Animés | Mouvement réduit |
| Réfraction et reflets optiques | Réglables | Désactivés | Désactivés |
| Dégradés des composants | Conservés | Conservés | Couleur intermédiaire |
| Flou CPU des matériaux | Filtre de référence, mémorisé | Filtre à résolution réduite, mémorisé | Aucun |
| Halos | Complets | Atténués | Désactivés |
| Ombres décoratives | Conservées | Désactivées | Désactivées |
| Plafond GPU adaptatif | Haute qualité, 120 Hz | Qualité moyenne, 90 Hz | Basse qualité, 60 Hz |

Ces plafonds ne promettent pas une fréquence physique d’affichage. Le chemin
CPU conserve sa cadence adaptée au matériel et ses régions de dommages. En
Low, une feuille translucide échantillonne le fond public plutôt que le texte
non filtré d’une application. Le fond d’écran reste mémorisé ; ses couleurs ne sont pas recalculées à chaque
image. Son échantillonnage suit légèrement les swipes en Maximum et Équilibré ;
Low et les animations réduites conservent une pose fixe.

Le contrat `gen_system::graphics::Mode` ne contient aucune adresse, ISA ni règle
propre à un périphérique. Le rasteriseur CPU et l’enregistreur GPU appliquent la
même préférence ; les caches de matériaux, fenêtres et sources privées sont invalidés
à chaque changement. Les mesures Rendu / Échelle / Transfert sont remises à zéro
pour comparer chaque profil sur une nouvelle période.

La préférence d’accessibilité « animations réduites » reste indépendante : Low
impose temporairement un mouvement réduit sans effacer ce choix. Quitter Low
restaure donc le comportement demandé auparavant. Le réglage de réfraction
reste également mémorisé lorsqu’un profil le désactive.

En Maximum, la couronne réfractive commune mesure
`clamp(rayon / 2, 2, 18)` unités logiques ; le centre reste sans déformation.
Sur le fond d’écran public, les sources nette et filtrée sont mélangées selon
le rôle du matériau. Une feuille au-dessus de contenu composé transmet
uniquement sa source filtrée : le texte sous-jacent ne revient pas par mélange
avec le net. La réfraction déplace toujours cette source filtrée et le reflet
de couronne conserve la source nette ; la teinte reste translucide.
Équilibré conserve uniquement la source filtrée, sans réfraction ni reflet ;
Low conserve le repli public sans flou. Le contraste renforcé utilise des
surfaces opaques dans les trois profils. La valeur sauvegardée 0 reste plate,
les nouvelles installations commencent à 90 et les préférences historiques
gardent leur valeur. Le cache de géométrie public reste borné à 53 376 octets,
sans pixels privés et sans allocation pendant le rendu.
La concentration optique resserre la couronne de Bulle à Diamant ; elle reste
enregistrée dans les profils qui désactivent l’optique. Elle ne change pas le
contour dessiné, le filtrage privé ou les paramètres de sécurité.

Le superviseur accuse réception d’un changement après la transaction de
persistance. Le choix est un objet supplémentaire authentifié et chiffré avec
Gen-Cypher v7, disponible avec ou sans compte cloud. Un indice public de démarrage
ne sert qu’à l’apparence avant déverrouillage ; le record authentifié reprend
l’autorité une fois le coffre ouvert. Un record présent mais invalide ne devient
jamais un choix silencieusement accepté.

Le record historique de configuration conserve son format OGSC v2. Cette
extension séparée permet au noyau OGEN précédent d’ouvrir le coffre lors d’un
retour à l’image connue. Aucun paramètre cryptographique ou droit d’application
ne dépend du profil graphique.

## Vérification

```sh
source scripts/env.sh
python3 scripts/smoke_graphics_modes.py --gic 3
python3 scripts/smoke_cpu_scaler.py --gic 3
cargo run --offline --locked --release -p gen-simulator -- --graphics-demo --output artifacts/graphics-modes/frame.ppm
```

Le parcours QEMU sélectionne les profils depuis l’interface, attend leur
enregistrement, puis vérifie la veille et le profil restauré après redémarrage.
Le test ARM compare les pixels des routines accélérées avec les références
portables et vérifie le rétablissement des droits SIMD et des interruptions.
L’export du simulateur mesure seulement le rendu logiciel sur l’ordinateur hôte,
sans l’échelle ni le transfert du périphérique ; ce résultat ne vaut pas un gain
de FPS sur une tablette.


Les traces `continuity-v1` de contrôles, rails, Communication directe et
recherche de dossier utilisent la même définition et les mêmes données dans
les trois profils. La réduction de mouvement conserve le suivi direct et les
mêmes destinations de retour ; les pauses ne créent pas de route différente.
Maximum, Équilibré et Low restent des choix de qualité explicites, sans
modification des délais de sécurité ou des paramètres Gen-Cypher.

La mesure de cette refonte est **PENDING** dans
`artifacts/continuity-refactor/`. Comparer séparément les profils et conserver
froid, chaud, inversions, changements de source et verrouillage. Les coûts des
anciennes scènes Récents ne portent pas le nom des nouvelles traces de rails.
La galerie synthétique de `--launcher-demo` montre le profil de démonstration ;
elle ne constitue ni une comparaison de coût entre profils ni une mesure de
cadence matérielle.

Les réglages de transparence, bordure, teinte et palette sont décrits dans
[Apparence native](appearance.md). Ils restent mémorisés dans les trois profils ;
le contraste renforcé conserve sa priorité. Le modèle optique et ses reflets
plus visibles relèvent de Maximum, sans changer les valeurs initiales.
