# Client Matrix — cahier des charges v0.3

**Statut : validé le 2026-12-19 pour le développement.**

Changements depuis la v0.2 : V1 pour un seul utilisateur et dans Rex uniquement ; la vue Web passe en V2, comme miroir de ce qui se passe dans Rex ; le moteur est joint par une socket Unix en V1 ; salles vidéo et connexion ouvertes dans le navigateur via `rex open`.

Changements de la v0.2 : fils intercalés avec lu/non-lu par fil, onglets par fil, administration par commandes de chat, salles vidéo ouvertes dans le navigateur, authentification Synapse + MAS, avatars et GIF validés dans Rex, constats serveur et prérequis.

## Objectif
Un client Matrix convivial pour un usage quotidien sur un serveur Matrix. Il doit donner la même impression de fluidité au clavier et à la souris : retrouver un salon, identifier l’auteur au premier coup d’œil et suivre un fil sans perdre sa place ni le contexte. Les correspondants peuvent continuer à utiliser leur client Matrix habituel.

**V1 : un seul utilisateur (l’auteur du projet), dans Rex.** Le client s’intègre à un poste de travail organisé en fenêtres Rex : un salon ou un fil s’ouvre à côté du travail en cours.

## Expérience attendue
- **Fenêtre principale autonome** : tous les salons rejoints et les conversations directes, indicateurs de non-lus et recherche rapide. On ouvre un salon et on répond depuis cette fenêtre. « Tous » désigne la liste des conversations, pas une timeline qui mélange leurs messages.
- **Un salon visible à la fois** : avatars et noms lisibles, historique, champ de rédaction. Souris et raccourcis découverts à l’écran ; aucun mode Vim obligatoire ; pas un client façon iamb. Ne pas imposer de volet latéral pour lire un fil.
- **Fils intercalés dans la conversation** (inspiration Teams, sans le réordonnancement) :
  - Un fil **reste à sa place** chronologique, même lorsqu’il reçoit une nouvelle réponse ; il ne remonte pas en bas du salon.
  - Sous le message parent : nombre de réponses, nombre de réponses non lues et dernières réponses visibles ; « tout déplier » et « voir les N précédentes » pour les longs fils.
  - On **répond sur place** : le champ de rédaction du fil s’ouvre sous sa dernière réponse. Les messages qui arrivent ailleurs dans le salon ne font pas défiler la vue ; un repère « nouveaux messages ↓ » s’affiche.
  - Le dépliage garde le message parent fixe à l’écran ; seul ce qui suit descend.
  - Les réponses sont des fils Matrix standard, visibles comme tels dans Element.
- **Lu / non-lu et navigation dans les fils** :
  - Le salon et chaque fil ont leur propre position de lecture (accusés de lecture par fil Matrix).
  - Une réponse est lue lorsqu’elle a été effectivement visible à l’écran, pas au simple dépliage. Un fil replié qui reçoit des réponses reste non lu.
  - Repère « ↑ N fils actifs plus haut », raccourci « fil non lu suivant » qui déplie le fil et place la lecture sur la première réponse nouvelle, raccourci de retour au point de lecture précédent. Liste des fils actifs du salon en option.
- **Onglets à la demande, par salon et par fil** : action « ouvrir dans un onglet » depuis la fenêtre principale, pour un salon ou un fil individuel. L’emplacement (même fenêtre ou nouvel onglet Rex) dépend d’une préférence ; par défaut, la même fenêtre. Si la cible est déjà ouverte, sélectionner son onglet. La fenêtre principale reste utilisable. Fermer un onglet ne quitte ni le salon ni le fil ; brouillons (par salon et par fil) et non-lus cohérents entre les vues, position de lecture conservée dans chaque vue.
- **Salles vidéo et appels ouverts dans le navigateur** : depuis un salon vidéo ou un appel en cours (MatrixRTC / Element Call), action « Rejoindre dans le navigateur ». Le client n’embarque ni audio ni vidéo (Rex n’affiche que des terminaux) : il ouvre, via `rex open`, l’application d’appel Web configurée pour le serveur sur le bon salon. Le salon indique qu’un appel est en cours et qui y participe. N’utiliser que l’instance d’appel du serveur (pas de service d’appel tiers par défaut). **Décision du 2026-12-21** : en V1, l’application d’appel est réglée dans la configuration (`[call] url`) ; pas de client vidéo refait. L’essai d’ouverture dans l’application Element du Mac (lien `element://`) n’a pas fonctionné : **en attente** d’un Element Web sur le serveur, dont l’adresse sera la cible de `[call] url`.
- **Notifications** : une seule alerte par mention ou DM éligible, même lorsque le même salon est visible dans plusieurs vues. Ne pas inclure le texte d’un message dans l’aperçu par défaut. Cliquer une alerte ouvre la cible (salon ou fil) selon la même règle que les onglets. La livraison lorsqu’aucune vue n’est ouverte reste à qualifier.

## Interfaces
### V1 : Rex uniquement
- **Rex est la seule cible testée et prise en charge.** Hors de Rex, le client l’indique clairement ou fonctionne sans garantie ; aucun mode dégradé maintenu pour d’autres terminaux (Ghostty, kitty…).
- **Images** : avatars et images via le protocole graphique kitty, le seul pris en charge par Rex (moteur libghostty) d’après des sources tierces. **Validé dans Rex le 2026-12-19** (`kitten icat` : avatar PNG et GIF animé affichés). Reste à vérifier après détachement/rattachement d’une session persistante Rex. GIF animés lorsque le message est sélectionné ; sinon première image fixe. Repli : initiales et nom en couleur.
- **Style d’affichage au choix de l’utilisateur** : *cartes* (par défaut, à la Slack ou Teams : message dans une carte arrondie, avatar à gauche, heure à droite, fils sur un rail coloré sous la carte), puis *bulles de messagerie* et *flux aéré*. Le rendu de la conversation est un module interchangeable ; le reste de l’écran (liste des salons avec avatars, aperçus et pastilles de non-lus, champ de rédaction en bas, raccourcis) est commun.
- **Thème de couleurs au choix** (à terme) : un sélecteur de palettes, avec un thème par défaut « bleu nuit » et les grands thèmes de terminal (Catppuccin, Tokyo Night, Nord, Gruvbox, Dracula…). Les couleurs passent toutes par un seul module de thème, pour qu’ajouter une palette ne touche pas au reste de l’interface ; vérifier la licence de chaque palette reprise.
- **Collage de capture** : dans Rex, une image collée arrive sous forme de fichier PNG temporaire (observé le 2026-12-19), que le client envoie.
- **Onglets Rex** (documenté dans l’aide de la CLI Rex et testé le 2026-12-19 avec un salon fictif) : un onglet = une fenêtre Rex nommée d’après la cible (`rex window new <nom>`) ; « ouvrir » liste les fenêtres (`rex window ls --json`) et sélectionne celle qui existe (`rex focus <nom>`) au lieu d’en créer une seconde. Deux ouvertures successives ont donné une seule fenêtre.
- **Navigateur** : connexion MAS et salles vidéo s’ouvrent via `rex open`, qui ouvre l’adresse dans le navigateur de la machine où tourne l’application Rex et relaie les liens `localhost`.
- **Intégration Rex, pistes à tester** (fonctions décrites par l’API des blocs Rex ; usage pour Matrix non testé) :
  - *Reprise après redémarrage* (implémentée le 2026-12-19) : chaque fenêtre signale à Rex la commande qui la relance sur sa cible (protocole Program Resume, `OSC 7577`, révision 0.6, signé avec le jeton `OSC7577_TOKEN`), et retire ce signalement quand l’utilisateur la quitte volontairement. Rex accepte le signalement ; sans règle de confiance dans `init.lua`, il ne relance pas sans l’accord de l’utilisateur.
  - *Titre de l’onglet* (validé le 2026-12-19) : le client donne son titre à l’onglet (`OSC 2`) : « 🐷 maTrUIx » pour la fenêtre principale, pastille de couleur et nom pour un salon ou une personne, « 🧵 salon › début du message » pour un fil. Rex n’affiche pas d’image dans l’onglet (il ignore `OSC 1`) ; l’icône d’image reste réservée aux programmes qu’il reconnaît.
  - *État de l’onglet* (implémenté le 2026-12-19, protocole Program Status révision 0.4) : chaque fenêtre signale à Rex (`OSC 7501`, `app=matruix`) son titre et ses non-lus (« 2 non lus · 1 fil actif ») avec l’état `done`, `idle` sans nouveauté ; `blocked` (question) sera réservé aux mentions. Signalé seulement quand il change, retiré à la sortie. Rex affiche un indicateur dans la liste des sessions et sur les onglets en arrière-plan.
  - *Reprise sans confirmation* : règle de confiance `resume.trust.matruix` dans `~/.config/rex/init.lua` (créée le 2026-12-19 sur le poste de l’utilisateur ; à adapter au chemin du binaire installé).
  - *Reprise après redémarrage* : déclarer la commande de relance (`OSC 7577`) pour que les onglets de salon ou de fil se rouvrent sur leur cible.
  - *Notifications* : Rex sait afficher des notifications de bureau émises par un programme ; il ne peut servir que de canal d’affichage des alertes décidées par le moteur, jamais de seconde source.
  - *Souris et glisser-déposer* : Rex expose le mode de suivi de la souris ; un fichier déposé arrive sous forme de chemin, comme un collage.
- **Contenu « non vu »** : Rex avertit avant de fermer une fenêtre dont le contenu n’a pas été regardé (observé le 2026-12-19). L’interface n’écrit donc à l’écran que lorsqu’il y a du nouveau (pas d’horloge, d’indicateur de saisie ni d’animation hors message sélectionné), pour que l’avertissement garde un sens. Fermer un onglet ne perd rien : les non-lus restent dans le moteur.
- **Isolation de Rex** : tout ce qui est propre à Rex (onglets, état, reprise, notifications, `rex open`) passe par un seul module d’adaptation. Le moteur ne connaît pas Rex. Si Rex change d’API ou de licence, seul ce module est remplacé.

### V2 : vue Web, miroir de Rex
- Une vue Web reproduit ce qui se passe dans Rex : mêmes salons, fils, brouillons, non-lus et alertes, chaque vue gardant sa propre position de lecture. Ce n’est pas un second client : c’est une autre vue du même moteur.
- Valeur attendue : utilisation par d’autres personnes que l’auteur, accessibilité (lecteurs d’écran), rédaction riche, lecture longue et médias. Le client lourd éventuel serait cette vue Web dans une enveloppe native légère (pas d’Electron).
- **Préparé dès la V1** : le moteur expose un état et des commandes indépendants du terminal (aucune notion d’écran ou de terminal dans le moteur), et les adresses de salon et de fil sont communes à toutes les vues. Ajouter la vue Web revient à ajouter un client, sans refaire le moteur.
- Déclencheurs : un autre utilisateur, un besoin d’accessibilité, un problème de licence ou d’API Rex, ou une lecture longue jugée pénible dans Rex.

## Administration
- **Pas d’interface d’administration séparée** : l’administration passe par des **commandes de chat** (`/admin …`) avec complétion, aide intégrée et dépendance au contexte (salon courant, message ou membre sélectionné). Le menu contextuel à la souris propose les mêmes actions. Les commandes n’apparaissent qu’aux administrateurs.
- Les commandes sont définies une fois dans le moteur ; toute vue présente ou future en profite.
- Les résultats s’affichent **uniquement chez l’administrateur** (carte locale), jamais comme message envoyé dans le salon.
- Aiguillage : comptes, sessions et appareils → API Admin de MAS ; salons, médias, signalements → API Admin de Synapse.
- **Élévation à la demande** : la session de chat n’a jamais de droits admin. `/admin` déclenche une autorisation séparée (portée admin, nouvelle authentification dans le navigateur) de courte durée.
- Actions destructives : aperçu de l’effet, confirmation explicite, journal local des actions sans contenu de message.
- **Périmètre V1** : modération de salon selon les droits Matrix standard (sujet, retrait de message, droits des membres), avec confirmation pour les actions destructives ; administration serveur **en lecture seule**. Actions serveur destructives après le pilote.

## Connexion et architecture
- Un serveur (Synapse, authentification déléguée à MAS) et un compte pour le premier périmètre. La collaboration ne nécessite pas que le client se connecte à un second serveur.
- Authentification OAuth 2.0 via MAS dans le navigateur système (ouvert via `rex open`), retour vers une adresse locale (loopback), puis retour dans le client. Vérifier la réutilisation de la session lorsque l’IdP l’autorise et tester la clé matérielle ou la passkey sur un compte de test. Qualifier l’enregistrement du client sans changer le serveur.
- **Moteur local** : un service local détient l’unique session Matrix (et l’unique jeton de renouvellement), synchronise une seule fois et porte le chiffrement, les brouillons, les non-lus, la décision des notifications et les commandes d’administration. Chaque fenêtre Rex est un processus client de ce moteur. Le code est découpé en modules (moteur, décision des alertes, affichage des alertes, routeur « ouvrir <adresse> », adaptateur Rex) ; un processus séparé supplémentaire n’est ajouté que si un essai l’impose (par exemple l’affichage des notifications macOS).
- **Transport V1** : socket Unix réservée au compte de l’utilisateur (droits 0600), aucune écoute réseau, pas même sur loopback. **En V2** seulement, avec la vue Web : API locale sur loopback uniquement, contrôle des en-têtes Host et Origin (y compris WebSocket), secret par installation.
- Une adresse stable par salon et par fil, et une commande « ouvrir » unique, utilisées par les onglets, les alertes et les vues.
- Pas de dépendance à Rex pour le protocole Matrix.
- Pas d’Electron. Réutiliser un SDK Matrix maintenu. Ne pas inventer de chiffrement ; protéger les données locales, ne pas journaliser les secrets ou le contenu des messages, ne rien synchroniser vers un autre hôte par défaut.

## Critères d’acceptation pour le premier pilote
1. Ouvrir A dans la fenêtre principale, l’ouvrir dans un onglet Rex puis répéter l’action : un seul onglet dédié ; fermer l’onglet ne quitte pas A. Passer dans B puis revenir sur A conserve le brouillon. Même essai avec un fil de A ouvert seul dans un onglet.
2. Poster une question, puis un autre sujet ; recevoir une réponse tardive au premier message. La question reste à sa place ; son fil indique une réponse non lue ; « fil non lu suivant » y mène, le dépliage intercale la réponse sous la question, sans la dupliquer ni voler la position de lecture. Répondre sur place. Element voit le même fil, ses réponses et l’état de lecture.
3. Depuis une session de test locale, terminer l’authentification MAS dans le navigateur et retrouver le bon compte. Vérifier séparément la lecture d’un salon chiffré et la vérification/récupération du nouvel appareil.
4. Recevoir une mention dans un salon déjà ouvert dans deux fenêtres Rex : une seule notification ; un clic ouvre la bonne cible. Tester séparément la situation où aucune fenêtre n’est ouverte.
5. Avec plusieurs auteurs, identifier l’expéditeur grâce à son avatar et son nom dans Rex. Ouvrir, replier et changer de salon aussi bien au clavier qu’à la souris. Essai sur macOS avant de promettre la parité Linux.
6. Dans un salon vidéo fictif : l’appel en cours et ses participants sont visibles ; « Rejoindre dans le navigateur » ouvre l’instance d’appel du serveur sur ce salon. Element voit le même appel.
7. Avec un compte de test administrateur : `/admin salon info` et `/admin user info @x` affichent un résultat visible seulement par l’administrateur, après élévation ; aucune action destructive serveur n’est proposée.

## Décisions de développement (2026-12-19)
- **Langage et SDK** : Rust avec matrix-rust-sdk ; interface terminal avec ratatui (et ratatui-image pour le protocole graphique kitty).
- **Jalon 1 — maquette fictive dans Rex** : moteur factice en mémoire avec deux salons fictifs, sans serveur ni compte. Il valide les fils qui restent à leur place, le dépliage et la réponse sur place, le lu/non-lu par fil, les onglets Rex, les avatars, la souris et la règle « n’écrire à l’écran que s’il y a du nouveau ».
- **Jalon 2 — branchement Matrix** : vrai moteur sur matrix-rust-sdk, avec le compte de test d’abord (voir le prérequis « données de test »).
- **Compte de production** : branché seulement après que le jalon 2 a validé la connexion MAS, le chiffrement et la vérification de l’appareil sur le compte de test (critère 3) ; d’abord en lecture et dans des salons de test, sans `/admin`. **En service depuis le 2026-12-21**, sans `/admin`.

## Constats serveur (sysops, 2026-12-19, lecture seule)
Détails techniques (versions, adresses internes, comptes) conservés côté sysops, hors de ce dépôt public.
- **Synchronisation et fils** : sliding sync simplifié annoncé actif ; accusés de lecture par fil annoncés (Matrix ≥ 1.4). Non testés en session authentifiée.
- **Enregistrement du client** : enregistrement dynamique ouvert, client public avec PKCE S256. La politique MAS accepte une URI de retour HTTP vers `127.0.0.1` pour un client `native`, et exige un `client_uri` HTTPS distinct. Parcours complet et choix du port à l’autorisation non testés.
- **IdP** : ZITADEL derrière MAS ; passkeys et clés U2F autorisées par la politique par défaut, MFA non forcé. Jetons de renouvellement : 30 jours d’inactivité, 90 jours au maximum.
- **Droits admin** : un seul compte peut demander la portée admin Synapse ; le compte de test ne le peut pas.
- **API Admin de MAS** : activée, mais seulement sur un écouteur interne utilisé par l’outil d’administration existant ; bloquée côté public.
- **Compte de test** : existe et est actif, mais n’a aucun salon. Il n’y a pas de compte de test administrateur.
- **Appels** : LiveKit et le service de jetons sont démarrés et routés. **Pas d’Element Call auto-hébergé identifié**, et la configuration publique (well-known) n’annonce aucun backend d’appel (`rtc_foci`). Aucun appel testé.

## Questions restantes et prérequis serveur (décision séparée, aucun changement fait)
1. **Salles vidéo** : déployer une instance Element Call et annoncer le backend d’appel dans le well-known, sinon « Rejoindre dans le navigateur » n’a pas de cible.
2. **Commandes `/admin` sur les comptes** : quel chemin d’accès à l’API Admin de MAS depuis le poste de l’administrateur (Teleport, réseau d’administration) ? L’API Admin de Synapse est-elle joignable depuis le poste ?
3. **Données de test** : créer deux salons fictifs (dont un chiffré) et un salon vidéo pour le compte de test, ainsi qu’un compte de test administrateur distinct et limité.
4. **`client_uri`** : quelle page HTTPS publique déclarer pour le client ?

## À décider ensemble
- Fin de l’essai Rex : avatars, GIF, collage de capture et sélection d’un onglet existant validés le 2026-12-19 ; restent la souris dans une interface terminal et les images après rattachement d’une session.
- Comportement des alertes quand aucune fenêtre n’est ouverte ; fallback macOS à décider.
- Chemin d’accès à l’API Admin de MAS pour le client, et déploiement d’Element Call (changements serveur, voir les prérequis ci-dessus).
- Hors périmètre initial : multi-serveur, audio/vidéo intégrés au client (seule l’ouverture dans le navigateur est prévue), vue Web et client lourd (V2), autres terminaux que Rex, applis mobiles, administration serveur destructive, exécution distante, moteur graphique dédié.
- Aucun changement du serveur sans décision explicite ; branchement du compte de production selon les conditions des décisions de développement.
