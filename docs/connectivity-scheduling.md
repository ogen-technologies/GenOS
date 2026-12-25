# Ordonnancement et transport résident

Ce document décrit les mécanismes implémentés. Il complète les contrats
[d'efficacité](performance-contracts.md) et de [sécurité](security.md) ; il ne
constitue pas une qualification téléphonique ou matérielle.

## Quatre propriétaires CPU0

`gen_hal::dispatch::Dispatcher` décide entre quatre contextes fixes. Le noyau
ARM64 sauvegarde réellement leurs frames, conserve leurs piles indépendantes
et programme l'échéance physique correspondante. Ce ne sont pas quatre threads
matériels ni une isolation EL1 entre services.

| Contexte | Réservation pendant une UI active | Propriété |
| --- | --- | --- |
| UI | capacité restante | saisie, animation, présentation |
| Resident | 1 ms toutes les 5 ms | transport et échéances courtes, sans allocation ni attente |
| Interactive | 1 ms toutes les 5 ms | travaux interactifs bornés, mémoire propre |
| Background | 1 ms toutes les 10 ms | registre, stockage, crypto et exécution EL0 existants |

Les réservations Resident et Interactive ne sont activées que par
`install_context`, puis par une demande réelle `wake_context`. Aucun contexte
vide ne tourne pour remplir cette architecture. UI et Background conservent
leur API historique. Quand UI cède explicitement son temps, Background peut
utiliser le temps disponible par quanta d'au plus 1 ms ; un déverrouillage ou
une installation ne sont donc pas artificiellement ralentis au repos.

Le choix et la comptabilité parcourent quatre entrées, sans allocation. Un
réveil ne renouvelle pas le crédit CPU. Les dépassements sont comptés, y compris
quand un propriétaire rend la main après plusieurs périodes. Les pauses IRQ et
le temps des autres contextes sont exclus de l'horloge d'exécution EL0. Le
contrôle de révocation reste exécuté avant la reprise d'une frame EL0 suspendue.
Une régression de l'horloge est une erreur, pas un nouveau budget.

Les appels de sommeil revérifient atomiquement la file sous garde IRQ puis
cèdent le contexte. Une demande arrivant entre cette vérification et la cession
reste prête. En l'absence de travail et d'échéance, le dispatcher n'ajoute aucun
réveil périodique ; il ne remplace pas les autres échéances matérielles de l'OS.
Les budgets ne bornent pas à eux seuls les interruptions, DMA ou sections qui
masquent les IRQ : aucune garantie universelle de latence temps réel n'est
annoncée.

Deux piles s'ajoutent aux piles UI et service existantes : Resident 256 Kio et
Interactive 512 Kio, chacune avec une page de garde non mappée de 4 Kio. Le coût
fixe total supplémentaire est **776 Kio**. Le linker maintient la limite de la
réservation du BSP ; le MMU ne mappe que les intérieurs RW/NX. Le passage terminal
en mode charge vérifie le repos des propriétaires optionnels et nettoie aussi
ces régions dans la maintenance des caches.

L'allocateur commun n'a pas été rendu préemptible : ses métadonnées restent
protégées par leur garde IRQ. Le modèle contient un verrou de propriétaire du
tas, mais le noyau ne l'active pas sans arènes et contrats d'allocation adaptés.
Installer un propriétaire Resident/Interactive exige donc de respecter son
contrat de mémoire ; leur présence ne rend pas sûrs des `&mut` partagés entre
services. La connectivité actuelle du service supervise les états disponibles
du BSP. Elle ne déclare pas un pilote résident actif quand le BSP n'en possède
pas.

## Un seul propriétaire du lien réseau

`gen_network::resident::NetworkOwner<D>` possède exclusivement le périphérique,
une interface smoltcp, les voisins et les sockets UDP/TCP. `DatagramOwner` reste
un alias compatible. `Connection::on` ouvre un flux dans ce même propriétaire ;
`Connection::new`, conservé pour les anciens téléchargements, construit une
instance exclusive de ce propriétaire. L'ancien transport Ethernet parallèle
est retiré. Une composition multiprotocole crée un seul `SharedNetwork` et
réutilise ses handles ; elle ne construit pas plusieurs `Connection::new` sur
le même lien.

Huit canaux UDP conservent deux datagrammes entrants et sortants de 1 232 octets
(39 424 octets), et 19 712 octets de buffers de sockets. Quatre flux TCP réservent
chacun 16 Kio RX et 16 Kio TX, soit 128 Kio supplémentaires. Les buffers et
métadonnées sont alloués une fois à la construction ; la progression et les
files n'allouent pas. Les limites de trame/IP restent explicites, sans
fragmentation implicite pour agrandir un message UDP.

`SharedNetwork` est un `Rc<RefCell<_>>` **limité à un unique contexte superviseur**.
Il n'est ni `Send`, ni un mécanisme de partage sous préemption entre Resident,
Interactive et Background. Ces contextes doivent échanger commandes et handles
par leurs files. Les emprunts internes emploient `try_borrow_mut`, finissent
avant tout `await`, et la progression partagée consomme une seule tranche de
huit paquets RX/TX par milliseconde, commune à toutes les connexions. Le
superviseur réveille le propriétaire sur entrée, capacité rendue ou échéance ;
aucune boucle d'attente ni horloge périodique n'est cachée dans les futures.

Le superviseur conserve maintenant le lien fourni par le BSP dans
`kernel::service::network`, initialisé à la première demande admise. Le G-Store
ouvre un flux de ce propriétaire au lieu de réinitialiser le périphérique pour
chaque téléchargement. Le flux capture son époque avant la création du futur
TLS : différer le premier poll ne permet pas de contourner une révocation.
Annuler un téléchargement efface ce flux, sans réinitialiser les autres
consommateurs du lien. Verrouillage et changement d'époque retirent les flux
Application ; fermeture durable et faute retirent aussi System. Les échéances
du propriétaire sont fusionnées avec celles du superviseur ; aucune nouvelle
animation ni attente dans l'UI n'est ajoutée. Le test `shared_fetch` vérifie
notamment l'annulation avant le premier poll et la réutilisation du lien ; les
annonces ARP publiques du lien ne sont pas assimilées à des données applicatives.

Le patch local ciblé [smoltcp 0.14.0](../vendor/smoltcp/ORIGIN.md) ajoute des
méthodes d'effacement des buffers complets, pas seulement des indices. Il ne
modifie ni format réseau ni algorithme TCP. Fermeture, révocation, faute et Drop
effacent les charges ; les octets TCP remis au consommateur sont également
effacés. Des tests avec stockage emprunté prérempli vérifient les buffers
complets après réutilisation. Le hash et la licence de la source amont sont
conservés ; cela ne constitue pas un audit indépendant de smoltcp.

Chaque handle lie slot, numéro de génération, autorité et époque. Les époques
Application et System sont indépendantes : verrouiller l'UI peut retirer ses
flux sans supprimer une inscription opérateur autorisée. Une révocation System
ferme ces derniers. Ce contrat doit être appliqué par le courtier système ; le
type `Authority` n'est pas une autorisation accessible directement à EL0. Les
paquets déjà remis au pilote ne peuvent pas être rappelés.

Les échéances respectent l'expiration des canaux et le recul de résolution des
voisins. Un lien au repos n'ajoute pas de sondage. Un pilote bloqué peut demander
une nouvelle progression bornée ; il ne bloque pas l'appelant. UDP reste un
transport avec pertes : la petite file de socket peut rejeter une rafale, et
`submitted` compte une remise au lien, pas un accusé de réception du pair.
Le cache de voisins et les sockets sont conservés par le propriétaire. L'épuisement
des huit trames RX et le blocage TX programment une reprise à 1 ms pour ne pas
dépendre d'une nouvelle interruption sur front. Les paquets TCP d'un socket
fermé ne restaurent pas son ancien numéro de génération.


## DNS incrémental

`gen_network::dns` encode A, AAAA, SRV et NAPTR, et décode également les CNAME.
Le décodeur valide l'identifiant, la question, la classe et les limites de
message ; il conserve le propriétaire et la section de chaque enregistrement.
Une réponse additionnelle ne devient pas automatiquement une réponse autorisée.
Un échec supprime tous les résultats partiels.

Les bornes sont 4 096 octets pour le codec, 64 enregistrements sur le fil, 255
octets par nom et 32 sauts de compression par nom. Les pointeurs vont uniquement
vers l'arrière ; cycles et dépassements sont rejetés. Les cibles SRV et NAPTR
interdisent la compression conformément à [RFC 2782](https://www.rfc-editor.org/rfc/rfc2782.html)
et [RFC 3403](https://www.rfc-editor.org/rfc/rfc3403.html). Le format général et
la question suivent [RFC 1035](https://www.rfc-editor.org/rfc/rfc1035.html).
Les noms acceptent les labels ASCII usuels, les labels de service et les
A-labels IDNA déjà convertis ; aucune conversion Unicode implicite n'est faite.
Les expressions NAPTR restent des données empruntées, jamais du code exécuté.

`dns::Exchange` conserve une requête de 271 octets au maximum et un canal exclusif
ayant une expiration. Chaque appel effectue au plus une réception, un décodage
borné et un envoi, sans sommeil ni allocation. Quatre tentatives maximum sont
espacées de 500, 1 000 puis 2 000 ms, dans un délai absolu choisi par l'appelant.
Une saturation retarde le prochain essai de 20 ms au plus jusqu'à l'expiration.
L'identifiant et le port source doivent provenir d'un aléa système ; l'appelant
choisit le résolveur selon la politique du lien. La corrélation UDP ne remplace
ni DNSSEC, ni l'identité TLS, ni l'autorisation opérateur.

Les réponses tronquées sont signalées pour un repli TCP distinct : ce repli,
le cache DNS, le suivi automatique des CNAME/NAPTR, la sélection pondérée SRV,
DHCP/SLAAC et l’orchestration par profil restent à raccorder. Les essais
transportent de vrais messages DNS sur des paquets UDP IPv4/IPv6 en mémoire ;
ils ne prouvent pas la compatibilité d'un réseau opérateur réel.


`dns::SharedExchange` utilise également ce propriétaire partagé, ferme son canal
à l'annulation et au Drop, et ne crée pas de résolveur ni de deuxième pile.

## HTTP/TLS en flux pour les services

`gen_network::http_stream` encode HTTP/1.1 et transfère des corps avec un scratch
fixe inférieur à 14 Kio. `Task` possède un futur et deux files de deux fragments
de 4 Kio (entrée et sortie), plus une requête bornée. `provide_body` refuse
atomiquement une file pleine ; `read_response` livre les fragments provisoires.
Le succès du cadrage HTTP ne remplace pas le commit du journal MMS. Un test
transfère 300 Kio dans chaque sens sans tampon de corps dans le transport.

Le profil impose `Content-Length`, refuse les longueurs ambiguës, réponses
compressées/chunked ou tronquées et injections de lignes ; aucune redirection
ni reprise automatique d'un POST n'est effectuée. Le port HTTP explicite est
séparé du nom de serveur TLS. Un profil opérateur doit admettre le HTTP clair ;
un échec TLS ne peut jamais y basculer. Proxy HTTP, réponse close-delimited et
chunked restent des extensions à implémenter, pas des succès simulés.

Le mode TLS utilise la validation WebPKI et la primitive TLS existantes, avec
racine, identité et heure civile injectées. **Le handshake conserve des
allocations bornées de certificats/records et du calcul crypto ; `Task::poll`
s'exécute dans le contexte service/Background, pas dans les callbacks UI ni
sous une garantie Resident de 1 ms.** La preuve zéro allocation concerne la
progression des sockets et les files, pas le handshake. Une séparation en
worker et files reste nécessaire avant d'admettre ce dernier dans un contexte
Resident préemptible. Annuler la tâche ferme le flux et efface ses files.

## SIP protégé et média sur le même lien

`gen_ims::host::Bearer` place `gen_network::protected::Device` entre le périphérique
PDP et l'unique propriétaire résident. Le transformateur possède trois scratches
de 1 514 octets ; il valide les en-têtes IP, recalcule longueur/checksum après ESP,
réserve 40 octets dans le MTU interne et refuse fragments/options IPv4 ou chaînes
d'extensions IPv6. Aucun échec ESP ne réautorise le paquet en clair. L'admission
initiale REGISTER est bornée dans le temps et par tuple/transaction ; la suite SIP
passe par les associations effectivement installées et la preuve réciproque.

Les réservations UDP peuvent rester sans pair : elles n'émettent ni ne livrent
aucun paquet avant `bind_peer`, et cette liaison est immuable. `discard` efface les
files sans changer l'admission ; `close`, expiration et révocation effacent aussi
les buffers smoltcp. `MediaAccess` réserve ces canaux pour RTP/AVP uniquement après
sélection du format. La liaison finale exige une inscription valide et installe
un sélecteur exact adresse/ports/payload. Le canal est fermé dès révocation, avant
l'arrêt audio asynchrone. RTP/AVP suppose une admission explicite du bearer média ;
il ne fournit ni SRTP ni un tunnel ePDG. L'inscription TCP est testée par un pair
indépendant ; les dialogues et SMS Host restent UDP tant que l'acceptation TCP
serveur n'est pas raccordée.

Le propriétaire média est toujours pompé pour l'arrêt même sans dialogue SIP
actif. Une seule observation média peut attendre sous backpressure signalisation,
et les échéances PCM/DTMF/Stop sont fusionnées avec celles du réseau. Le détail des
capacités réellement négociées, refus et budgets fixes figure dans
[gen-ims](../crates/ims/README.md) et [gen-media](../crates/media/README.md).

## Validation ciblée

- `cargo test --offline -p gen-hal --test dispatch` : budgets, temps IRQ,
  réveils, repos sans échéance, capacité UI et prêt du temps CPU inutilisé.
- `cargo test --offline -p gen-network --test dns --test resident --test http_stream` : paquets
  IPv4/IPv6, Ethernet/IP brut, zéro allocation, files, révocations, délais DNS,
  compression malformée, troncatures et publication atomique des résultats.
- `cargo clippy --offline -p gen-network -p gen-hal --all-targets -- -D warnings`.
- L'image ARM64 `el0-selftest` contient une sonde des quatre piles : préemption,
  canaris, sommeil/réveil et arrêt des deux propriétaires optionnels avant les
  sondes d'isolation EL0 existantes. Son marqueur est
  `SCHEDULER_TEST four-context-preemption: PASS` ; une compilation seule ne vaut
  pas passage de cette sonde sur QEMU.

Aucune de ces validations n'utilise un coffre personnel ou une tablette.

La validation ARM64 initiale a produit le marqueur des quatre contextes, les
sondes EL0 et le retour du superviseur après exécution d'Atlas sur
GICv2 et GICv3. `artifacts/connectivity-qemu-final.log` conserve les résultats ;
les compilations finales ont passé le contrôle de provenance des sources.
Le test permanent `scripts/smoke.py::user_probes` exige le marqueur des quatre
contextes sur les deux parcours. Le premier relevé de diagnostic
`artifacts/connectivity-scheduler-gic3.log`, produit pendant des modifications
concurrentes, reste distinct de cette validation finale.

`scripts/smoke_connectivity.py --gic 3` ouvre les quatre pages Connexions par
la vraie UI, vérifie les échanges avec le service, le retour et le verrouillage
sur une session QEMU jetable. Les captures et la trace sont dans `artifacts/`
(préfixe `connectivity-gic3`, journal `connectivity-qemu-ui.log`). Les radios
absentes restent indisponibles ; ce parcours ne simule pas de succès opérateur.

La passe de consolidation conserve son nouveau parcours UI dans
`artifacts/connectivity-final-qemu-ui.log`. Le test
`scripts/smoke_telephony_el0.py --gic 2` utilise deux disques synthétiques : le
disque sans marqueur est refusé et reste identique octet pour octet ; seul le
disque de taille et de sentinelle exactes est provisionné. Chaque VM exécute les
35 cas EL0 historiques et leur marqueur de fin. La seconde vérifie aussi
38 marqueurs téléphonie, dont bornes de pointeurs, identité réelle du caller,
rejeu, annulation, droits et zéro I/O pendant les SVC 21–24. Le test de faute
du coffre passe ensuite sur la vraie pile Background et vérifie le retrait
avant nettoyage et la réouverture authentifiée. Il ne grossit aucune pile et
ne crée pas de seconde Interface. Les journaux
`artifacts/telephony-el0-validation.log`, `telephony-el0-gic2-valid.log` et
`telephony-el0-gic2-refused.log` conservent cette preuve, distincte d'un essai
physique de modem ou de présentation GPU.

`scripts/smoke_store.py --gic 3` valide aussi le consommateur TLS du propriétaire
réseau commun : catalogue authentifié, téléchargement et vérification du paquet
signé, accord explicite sur son éditeur, installation puis lancement du véritable
ELF ARM64. Le serveur TLS, ses clés et le disque sont jetables. L'entrée G-Store
de Paramètres émet la demande typée de catalogue ; ouvrir une session temporaire
ne permet pas de contourner l'admission au Store. La preuve est conservée dans
`artifacts/connectivity-final-qemu-store.log` ; elle ne qualifie pas un déploiement
du service distant, une connectivité radio ou les performances du réseau matériel.
