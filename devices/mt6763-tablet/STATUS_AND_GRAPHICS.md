# État matériel et présentation native

## Lectures système

La HAL commune transporte une heure UTC, un pourcentage éventuel, une tension
en millivolts et la présence éventuelle d’une alimentation externe. L’absence
de mesure reste explicite. **Paramètres → Appareil**, à côté de la gestion des
applications, présente ces valeurs et les temps CPU de rendu, de mise à l’échelle
et de transfert. Ces temps ne constituent pas une mesure du vsync.

Le BSP lit le MT6356 par le transport PWRAP déjà qualifié. Il vérifie l’identité
`0x5640` avant une demande de conversion ou de rechargement du RTC. Le calendrier
est relu après un rechargement borné des registres RTC ; les champs impossibles
sont refusés. Le compteur architectural à 13 MHz fait avancer l’échantillon UTC
entre les lectures, espacées de 60 secondes. Le fuseau IANA vient du profil OS.
Le rechargement conserve le bit de commande d’alimentation BBPU ; ce bit ne
conditionne pas la validité du calendrier. Les seuls bits des champs TC sont
extraits avant validation. Une erreur de calendrier, de transport ou d’attente
apparaît dans Appareil, sans fabriquer une heure de remplacement.
Le rechargement est maintenant une machine à états : identité, demande,
déclenchement, attente CBUSY puis champs calendaires. L’attente de 500 ms du
firmware exact est reproduite sans bloquer le rendu pendant ce délai. Le premier
CBUSY est lu après la demande, conformément au getter original. Une erreur
expose aussi un code d’étape et le dernier BBPU dans Appareil ; ce diagnostic
permet de distinguer le transport, le rechargement et le calendrier.

La lecture AP BATSNS utilise l’ADC 15 bits, la référence de 1 800 mV et le diviseur
3:1 du descripteur exact de cette carte. Une conversion est demandée toutes les
10 secondes puis interrogée sans attendre dans une boucle de rendu. Un résultat
non prêt ou hors limites reste indisponible. Le bit de détection chargeur indique
une alimentation présente ; il ne prouve pas un courant de charge.

Le remplissage de l’icône utilise une estimation par tension, marquée `~11%`
par exemple. Appareil conserve la tension brute et indique la nature estimée du
niveau. La référence vient de `/battery/battery0_profile_t2` du DTB sauvegardé,
normalisée sur l’index de décharge, avec lissage Q8 et hystérésis. Les courbes de
température du firmware sont identiques : cette référence n’est pas un
étalonnage de la cellule réelle. La charge, la température, le vieillissement
et la chute de tension sous charge affectent l’estimation. Aucun seuil de
coupure électrique n’en dépend. Le comptage coulombique, la compensation et
l’étalonnage de la jauge restent à qualifier sur cet exemplaire.

Les images d’initialisation et de diagnostic désactivent ces nouvelles écritures
PMIC. Seule la variante permanente les active. `status_check.py` exécute hors ligne
les getters et le protocole RTC de la sauvegarde originale sur des réponses
synthétiques, puis vérifie les descripteurs ADC et la sélection de source OVL.
Il inclut aussi le contrôle PWM décrit dans [POWER.md](POWER.md) et l’oracle
`rtc_wait_check.py`, qui exécute l’attente originale avec une horloge synthétique.
Ce contrôle n’atteste pas encore une mesure matérielle ; aucun code de l’ancien
noyau n’est lié à OGEN.

## Coût du chemin graphique

L’ancien présentateur écrivait trois images entières de 800 × 1 280 × 4 octets,
soit **12 288 000 octets par image**, même pour l’animation locale de la loupe.
La HAL transporte maintenant la région physique exacte affectée, avec les
voisins nécessaires au filtrage bilinéaire. Le présentateur ne transfère que
les lignes correspondantes depuis son tampon complet en mémoire cachée.

La sélection des couches OVL est lue sans programmation de DSI, d’overlay ou
d’horloge. Seuls des adresses de tampon, dimensions et pitch strictement conformes
au handoff peuvent sélectionner une destination. Une adresse traduite ou inconnue
conserve le repli sur les trois tampons fixes ; aucune adresse d’écriture n’est
construite à partir d’un registre périphérique.

Quand une seule source est identifiée, une image complète demande **4 096 000
octets**, soit 66,7 % de copies scanout en moins. Les régions locales réduisent
encore ce volume. Ces proportions concernent les octets copiés, pas un gain de
FPS mesuré. Lors d’un verrouillage ou du passage à l’affichage noir, les trois
tampons sont d’abord assainis avec l’image publique/noire. Un changement de source
déclenche également une copie complète pour éviter des pixels périmés.

Le rendu de cette carte reste logiciel ; l’accélération GPU native reste à porter.
Rust n’élimine ni le coût du rasteriseur, ni celui de la mise à l’échelle et des
écritures dans une mémoire de scanout non cachée. Le BSP conserve donc un petit
lot de mesures séparant les trois étapes, avec la source affichée et les lectures
RTC/batterie. Device Lab décode uniquement les enregistrements de la session
fraîche, sans les promouvoir en preuve de FPS ou de jauge calibrée.

Les mesures utilisateur du 8 novembre 2026 sur l’image
`395266777849d3a5052f7594e47b6ab481ba9ca1e3d16fdb72c3f363bc864e2b`
sont **18,1 ms rendu + 25,1 ms échelle + 5,0 ms transfert**, soit 48,2 ms CPU.
La tension observée est 3 551 mV ; l’heure reste absente. Ce sont les références
physiques avant l’estimation de batterie et les nouvelles
[routines CPU communes](../../docs/cpu-graphics.md).

Sur la mise à jour `5143d9074c761cead00275b12746cf80b82e93791e2b0d10d41d5d4ee5e36714`,
l’observateur relève **15,4 ms + 8,0 ms + 4,9 ms = 28,3 ms CPU**, soit
**41,3 % de temps en moins** sur cette chaîne et **68,1 % sur l’échelle**.
Ces relevés utilisateur ne sont pas un benchmark de vsync ou de FPS. Le niveau
estimé est visible (~2 %, 3 448 mV) et la veille coupe complètement la lumière.
Le RTC affiche encore « délai dépassé » sur cette image.

La version suivante prépare les [trois profils communs](../../docs/graphics-profiles.md),
les mélanges SIMD des surfaces givrées, l’amortissement des gardes du filtre et
la copie opaque par blocs. Leurs gains supplémentaires et le RTC différé
restent à mesurer après déploiement.

## État de validation

OGEN, le tactile, le remplissage estimé de batterie et la veille avec extinction
du rétroéclairage puis réveil correct ont été observés sur `5143…`. Les contrats
Rust, les contrôles CPU hors ligne et les parcours QEMU qualifient la version
suivante sans toucher à la tablette. La mise à jour reste limitée à BOOT ; aucun
réenrôlement du volume existant n’est nécessaire.
