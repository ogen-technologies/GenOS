use super::*;
macro_rules! commands {
    ($( $(#[$meta:meta])* $variant:ident $name:literal $usage:literal $help:literal $policy:ident; )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Command {
            $( $(#[$meta])* $variant, )*
        }
        pub const COMMANDS: &[Spec] = &[
            $(
                $(#[$meta])*
                Spec {
                    command: Command::$variant,
                    name: $name,
                    usage: $usage,
                    help: $help,
                    policy: Policy::$policy,
                },
            )*
        ];
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    User,
    Direct,
    Admin,
    Config,
}
pub struct Spec {
    pub command: Command,
    pub name: &'static str,
    pub usage: &'static str,
    pub help: &'static str,
    pub policy: Policy,
}
commands! {
 Help "help" "[commande]" "Afficher les commandes ou une aide détaillée" User;
 Man "man" "commande" "Afficher l’aide d’une commande" User;
 Clear "clear" "" "Nettoyer l’affichage" Direct;
 History "history" "" "Historique privé de cet onglet" Direct;
 Echo "echo" "[texte…]" "Afficher du texte" User;
 Exit "exit" "" "Fermer cet onglet" Direct;
 Whoami "whoami" "" "Afficher le rôle courant" User;
 Id "id" "" "Identifier la session locale" User;
 Sudo "sudo" "commande" "Réauthentifier le propriétaire pour une seule opération" Direct;
 Status "status" "" "État de la session et des services" User;
 Uname "uname" "" "Système et architecture" User;
 Uptime "uptime" "" "Temps de fonctionnement" User;
 Date "date" "" "Horloge de la machine" User;
 Version "version" "" "Version du système" User;
 Hardware "hardware" "" "Matériel détecté" User;
 Cpu "cpu" "" "Architecture du processeur" User;
 Memory "memory" "" "Utilisation des tas" User;
 Gpu "gpu" "" "Rendu graphique actif" User;
 Display "display" "" "Définition et surface logique" User;
 Battery "battery" "" "Charge et alimentation" User;
 Pwd "pwd" "" "Répertoire courant" User;
 Cd "cd" "[dossier]" "Changer de répertoire" User;
 Ls "ls" "[dossier]" "Lister les enfants" User;
 Tree "tree" "[dossier]" "Lister les descendants" User;
 Mkdir "mkdir" "dossier" "Créer un répertoire" User;
 Touch "touch" "fichier" "Créer un fichier vide si absent" User;
 Cat "cat" "[fichier]" "Lire un texte ou l’entrée" User;
 Cp "cp" "source destination" "Copier un fichier sans écrasement" User;
 Mv "mv" "source destination" "Déplacer dans le même volume" User;
 Rm "rm" "chemin" "Supprimer un fichier ou un répertoire vide" Direct;
 Share "share" "fichier application" "Partager une copie lisible une fois pendant 60 s" Direct;
 Stat "stat" "chemin" "Informations du fichier" User;
 Grep "grep" "motif [fichier]" "Filtrer par texte littéral" User;
 Head "head" "[-n nombre] [fichier]" "Premières lignes" User;
 Tail "tail" "[-n nombre] [fichier]" "Dernières lignes" User;
 Sort "sort" "[fichier]" "Trier les lignes" User;
 Wc "wc" "[fichier]" "Compter les lignes, mots et octets" User;
 Set "set" "nom valeur" "Définir une variable locale ($nom)" User;
 Run "run" "fichier.ogen" "Exécuter un script local sans privilèges" Direct;
 Apps "apps" "" "Applications du catalogue" User;
 Open "open" "identifiant" "Ouvrir une application" Direct;
 Close "close" "identifiant" "Fermer une application" Direct;
 Ps "ps" "" "Applications en cours" User;
 Top "top" "" "Instantané des tâches et de la mémoire" User;
 Service "service" "[restart network]" "Services ou redémarrage du réseau" Config;
 Network "network" "" "État du transport réseau" User;
 Wifi "wifi" "[on|off|settings]" "État, réglages ou autorisation Wi-Fi" Config;
 Bluetooth "bluetooth" "[on|off|settings]" "État, réglages ou autorisation Bluetooth" Config;
 Usb "usb" "[on|off|settings]" "État, réglages ou autorisation USB" Config;
 Permissions "permissions" "list | revoke app ressource | grant app ressource secondes" "Droits des applications" Config;
 Audit "audit" "" "Journal des décisions" User;
 Lock "lock" "" "Verrouiller la session" Direct;
 Privacy "privacy" "" "Ouvrir la confidentialité" Direct;
 Power "power" "" "Alimentation et capacités" User;
 Reboot "reboot" "" "Ouvrir la confirmation de redémarrage" Admin;
 Shutdown "shutdown" "" "Ouvrir la confirmation d’arrêt" Admin;
 Energy "energy" "[on|off]" "État ou activation de l’économie d’énergie" Config;
 Desktop "desktop" "" "Retourner au bureau" Direct;
 Terminal "terminal" "" "Passer en plein écran" Direct;
 Settings "settings" "" "Ouvrir les paramètres" Direct;
 #[cfg(feature="maintenance")]
 Maintenance "diag" "inventory|drivers|memory|graphics|storage|interrupts|selftest" "Diagnostic de la machine de développement" Admin;
}
pub(super) fn spec(name: &str) -> Result<&'static Spec> {
    COMMANDS
        .iter()
        .find(|s| s.name == name)
        .ok_or(Error::NotFound)
}
impl Spec {
    pub(super) fn admin(&self, args: &[&str]) -> bool {
        match self.policy {
            Policy::Admin => true,
            Policy::Config => !matches!(args, [] | ["list"] | ["settings"]),
            _ => false,
        }
    }
}
pub(super) fn help(name: Option<&str>) -> Result<Text> {
    let mut out = empty();
    if let Some(name) = name {
        let s = spec(name)?;
        writeln!(out, "{} {}\n{}", s.name, s.usage, s.help).unwrap();
        if matches!(s.policy, Policy::Admin | Policy::Config) {
            out.push_str("Modification avec sudo uniquement.\n")
        }
    } else {
        out.push_str("OGEN Shell · help <commande>\n");
        for (i, s) in COMMANDS.iter().enumerate() {
            write!(out, "{:<12}", s.name).unwrap();
            if i % 3 == 2 {
                out.push('\n')
            }
        }
        out.push_str("\nExemples\n  apps | grep os.\n  echo bonjour > ~/note.txt\n  run ~/Scripts/demo.ogen\n");
    }
    Ok(out)
}
