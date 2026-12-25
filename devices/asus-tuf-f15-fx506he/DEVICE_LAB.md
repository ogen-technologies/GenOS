# OGEN sur ASUS TUF Gaming F15 FX506HE

**Cible de portage physique étudiée sous Ubuntu.** Carte FX506HE révision 1.0, firmware FX506HE.316. Le catalogue accepte l’inspection de la fiche. La recette q35 et ses clés de test restent réservées aux machines virtuelles. Une référence commerciale semblable peut avoir un autre câblage.

## Matériel observé

| Fonction | Observation Linux sur cette unité | Conséquence pour OGEN |
| --- | --- | --- |
| CPU et mémoire | Intel Core i7-11800H, 8 cœurs, 16 processeurs logiques, 32 Go installés | Le noyau x86-64 démarre sur le processeur d’amorçage de la VM. Activer les autres cœurs demande une gestion des piles, interruptions, ordonnanceur et invalidations de pages par CPU. |
| Firmware et DMA | UEFI, Secure Boot actif, Setup Mode inactif, 18 groupes IOMMU visibles | La sonde UEFI sait lire les tables ACPI en mémoire réservée. Ubuntu a fourni les noms des tables mais a refusé la lecture de leur contenu brut sans privilèges. La programmation VT-d reste à implémenter. |
| Dalle intégrée | eDP-1, 1920 × 1080, Intel Tiger Lake-H UHD `8086:9a60`, pilote Linux i915 | Le premier affichage peut exploiter un framebuffer offert par GOP. Le pilote de dalle Intel doit ensuite reprendre l’affichage, sa mémoire et le rétroéclairage. |
| Écran externe connecté | DP-2, 3440 × 1440, NVIDIA GA107M RTX 3050 Ti `10de:25a0` | Cette sortie dépend du second GPU. Sa mise en service, son alimentation, le rendu et le branchement à chaud nécessitent un portage distinct. |
| Disque système | Intel VMD `8086:9a0b` → pont `8086:9a0f` → Micron 2400 NVMe `1344:5413` | Le domaine Linux `10000` est une identité logicielle. La fenêtre de configuration et la redirection des interruptions doivent être découvertes auprès de VMD. Le lecteur NVMe a été exercé derrière un bus PCIe virtuel ordinaire. |
| Saisie et USB | Clavier interne AT/i8042, pavé ELAN1203 `04f3:307a` sur I²C-HID, xHCI PCH `8086:43ed` et Thunderbolt `8086:9a17` | Résoudre les ressources ACPI, GPIO et IRQ. Tester séparément la saisie interne et le secours USB. |
| Réseau | Realtek `10ec:8168`, Intel AX201 `8086:43f0`, Bluetooth USB `8087:0026` | Pilotes Ethernet, radio avec firmware compatible, transport Bluetooth et intégration HAL à développer. |
| Audio et énergie | Intel HD Audio `8086:43c8`, audio NVIDIA `10de:2291`, batterie BAT1, alimentation ACAD | Routage des codecs et sorties, gestion ACPI/EC, température, charge et veille/reprise à porter avant l’usage quotidien. |

La topologie reflète les connecteurs actifs pendant la capture. L’ordre `card0/card1` peut changer entre démarrages. Le Device Lab suit les liens sysfs jusqu’au contrôleur PCI correspondant. Les détails de l’unité restent dans le rapport local.

## Ordre de réalisation

1. **Entrée UEFI et diagnostic en RAM.** La sonde Rust énumère PCI I/O, le mode GOP actif de chaque handle et les tables ACPI MADT, MCFG et DMAR. Elle rend la main au firmware. Le chargeur OGEN sélectionne d’abord la console du firmware puis les autres GOP. L’ELF q35 conserve sa restriction au matériel virtuel. Pour un support externe physique, il faudra un chargeur signé par une autorité déjà acceptée et un chemin indépendant de retour au firmware.
2. **Prise de contrôle par le noyau.** Créer un BSP FX506HE qui choisit ses réservations dans la carte mémoire UEFI, installe ses tables de pages et découvre APIC, temporisateur et ECAM dans les tables validées. Préparer l’isolation VT-d, y compris les ressources réservées et l’invalidation, avant de confier des tampons aux périphériques. Commencer sur le processeur d’amorçage, avec écran GOP et saisie, puis démarrer les cœurs supplémentaires.
3. **Stockage et entrées.** Démarrer depuis un support externe dédié. Pour le stockage interne, énumérer les descendants de VMD et qualifier leur routage DMA et IRQ avant de sélectionner un namespace. Réutiliser le lecteur NVMe mono-commande. Ajouter ensuite les files asynchrones, la gestion des erreurs et le retrait, puis le volume A/B et la reprise sur écriture interrompue. Le disque Ubuntu et son mode VMD sont indépendants de cet essai. Raccorder le clavier, puis le pavé tactile et les contrôleurs USB à la HAL existante.
4. **Dalle Intel, puis écran externe NVIDIA.** Valider d’abord un bureau OGEN lisible en rendu CPU. Porter séparément la programmation des sorties, la soumission GPU, les clôtures de synchronisation et la récupération après défaut. Conserver les régions modifiées du compositeur, mesurer la cadence présentée et vérifier verrouillage, branchement à chaud et reprise. Les piles Linux de référence documentent les dépendances côté noyau et firmware. [Intel i915](https://docs.kernel.org/gpu/i915.html) · [Modules noyau NVIDIA](https://github.com/NVIDIA/open-gpu-kernel-modules)
5. **Poste utilisable au quotidien.** Raccorder les services réseau et audio, la gestion thermique, la batterie et les états de veille. Pour chaque pilote, établir le démarrage, la déconnexion, la reprise et le comportement de repli avant promotion du profil.

## Reproduire sur des périphériques virtuels

Depuis la racine du dépôt, ces commandes utilisent le firmware OVMF et des médias d’essai. La sonde générique se construit indépendamment du noyau q35 et du matériel ASUS.

```sh
source scripts/env.sh
python3 scripts/smoke_pc_firmware.py
python3 scripts/smoke_pc.py --screen 1920x1080 --features pc-nvme-selftest pc-input-selftest
python3 scripts/smoke_pc.py --screen 3440x1440 --dual-display
```

La première VM annonce quatre CPU, une unité de remappage Intel, une fenêtre ECAM, deux fonctions graphiques PCI, xHCI et un contrôleur NVMe. Le test vérifie les valeurs émises par le programme EFI. L’essai du noyau commun lit des secteurs distincts et vérifie leur contenu, le bouclage des files, les limites du namespace et l’arrêt du DMA avant de démarrer le bureau. Son média NVMe est une vue FAT virtuelle en lecture seule. Au démarrage, le noyau vérifie les adresses des contrôleurs d’interruptions déclarées par ACPI avant d’installer ses propres mappings. En 3440 × 1440, le test observe deux fonctions graphiques PCI et la mise en service d’une surface de bureau. La qualification des gestes, de la cadence GPU, du Wi-Fi, de la charge et de la veille sur l’ASUS reste ouverte.

La structure des tables et les commandes du contrôleur suivent les spécifications [ACPI](https://uefi.org/specs/ACPI/6.5/05_ACPI_Software_Programming_Model.html), [NVMe](https://nvmexpress.org/specification/nvm-express-base-specification/) et le [modèle NVMe de QEMU](https://www.qemu.org/docs/master/system/devices/nvme.html).
