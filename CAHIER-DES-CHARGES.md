# Client Matrix — cahier des charges v0.2

**Statut : brouillon à valider avant tout développement.**

Changements depuis la v0.1 : fils intercalés avec lu/non-lu par fil, onglets par fil, trois interfaces (navigateur, terminal, client lourd), administration par commandes de chat, salles vidéo ouvertes dans le navigateur, authentification Synapse + MAS, avatars et GIF validés dans Rex, constats serveur et prérequis.

## Objectif
Un client Matrix convivial pour un usage quotidien sur un serveur Matrix. Il doit donner la même impression de fluidité au clavier et à la souris : retrouver un salon, identifier l’auteur au premier coup d’œil et suivre un fil sans perdre sa place ni le contexte. Les correspondants peuvent continuer à utiliser leur client Matrix habituel.

## Expérience attendue
- **Vue principale autonome** : tous les salons rejoints et les conversations directes, indicateurs de non-lus et recherche rapide. On ouvre un salon et on répond depuis cette vue. « Tous » désigne la liste des conversations, pas une timeline qui mélange leurs messages.
- **Un salon visible à la fois** : avatars et noms lisibles, historique, champ de rédaction. Souris et raccourcis découverts à l’écran ; aucun mode Vim obligatoire. Ne pas imposer de volet latéral pour lire un fil.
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
- **Onglets à la demande, par salon et par fil** : action « ouvrir dans un onglet » depuis la vue principale, pour un salon ou un fil individuel. L’emplacement (même vue, nouvel onglet de l’interface, onglet Rex) dépend de la préférence configurée dans l’interface qui ouvre ; par défaut, la même interface. Si la cible est déjà ouverte, sélectionner son onglet. La vue principale reste utilisable. Fermer un onglet ne quitte ni le salon ni le fil ; brouillons (par salon et par fil) et non-lus cohérents entre les vues, position de lecture conservée dans chaque vue.
- **Salles vidéo et appels ouverts dans le navigateur** : depuis un salon vidéo ou un appel en cours (MatrixRTC / Element Call), action « Rejoindre dans le navigateur » disponible dans toutes les interfaces, y compris le terminal. Le client n’embarque ni audio ni vidéo : il ouvre l’application d’appel Web configurée pour le serveur dans le navigateur système, sur le bon salon. Le salon indique qu’un appel est en cours et qui y participe. N’utiliser que l’instance d’appel du serveur (pas de service d’appel tiers par défaut).
- **Notifications** : une seule alerte par mention ou DM éligible, même lorsque le même salon est visible dans plusieurs vues. Ne pas inclure le texte d’un message dans l’aperçu par défaut. Cliquer une alerte ouvre la cible (salon ou fil) selon la même règle que les onglets. La livraison lorsqu’aucune vue n’est ouverte reste à qualifier.

## Interfaces
- **Trois interfaces visées**, toutes vues du même état :
  1. **Navigateur** (vue Web servie en local) : interface de référence, livrée en premier.
  2. **Terminal** (dont onglets Rex) : lecture, réponse, fils, navigation et administration par commandes. Interface riche visée : avatars et images affichés via le protocole graphique du terminal (protocole graphique kitty, le seul pris en charge par Rex et Ghostty via libghostty d’après des sources tierces : ni Sixel ni iTerm2 ; repli en demi-blocs, puis initiales et nom en couleur). **Validé dans Rex le 2026-12-19** (`kitten icat` : avatar PNG et GIF animé affichés). Reste à vérifier après détachement/rattachement d’une session persistante Rex. GIF : animés dans Rex lorsque le message est sélectionné ; ailleurs, et hors sélection, première image fixe avec ouverture dans le navigateur. Collage de capture : dans Rex, une image collée arrive sous forme de fichier PNG temporaire (observé le 2026-12-19), que le client envoie ; ailleurs, lecture du presse-papiers par le programme local. Médias riches renvoyés vers le navigateur.
  - **Onglets Rex** (documenté dans l’aide de la CLI Rex et testé le 2026-12-19 avec un salon fictif) : un onglet = une fenêtre Rex nommée d’après la cible (`rex window new <nom>`) ; « ouvrir » liste les fenêtres (`rex window ls --json`) et sélectionne celle qui existe (`rex focus <nom>`) au lieu d’en créer une seconde. Deux ouvertures successives ont donné une seule fenêtre.
  - **Intégration Rex, pistes à tester** (fonctions décrites par l’API des blocs Rex ; usage pour Matrix non testé) :
    - *État de l’onglet* : signaler à Rex « mention » ou « non lus » via l’état de programme (`OSC 7501`).
    - *Reprise après redémarrage* : déclarer la commande de relance (`OSC 7577`) pour que les onglets de salon ou de fil se rouvrent sur leur cible.
    - *Notifications* : Rex sait afficher des notifications de bureau émises par un programme ; il ne peut servir que de canal d’affichage des alertes décidées par le moteur, jamais de seconde source.
    - *Souris et glisser-déposer* : Rex expose le mode de suivi de la souris ; un fichier déposé arrive sous forme de chemin, comme un collage.
  - **Contenu « non vu »** : Rex avertit avant de fermer une fenêtre dont le contenu n’a pas été regardé (observé le 2026-12-19). L’interface terminal n’écrit donc à l’écran que lorsqu’il y a du nouveau (pas d’horloge, d’indicateur de saisie ni d’animation hors message sélectionné), pour que l’avertissement garde un sens. Fermer un onglet ne perd rien : les non-lus restent dans le moteur.
  3. **Client lourd** : la vue Web dans une enveloppe native légère (pas d’Electron), sans seconde interface graphique à maintenir.
- Le terminal ne doit pas devenir l’interface unique ni ressembler à iamb ; il n’impose aucun mode Vim.
- Préférences d’affichage locales à chaque interface par défaut.

## Administration
- **Pas d’interface d’administration séparée** : l’administration passe par des **commandes de chat** (`/admin …`) avec complétion, aide intégrée et dépendance au contexte (salon courant, message ou membre sélectionné). Le menu contextuel à la souris propose les mêmes actions. Les commandes n’apparaissent qu’aux administrateurs.
- Les commandes sont définies une fois dans le service local ; toutes les interfaces en profitent.
- Les résultats s’affichent **uniquement chez l’administrateur** (carte locale), jamais comme message envoyé dans le salon.
- Aiguillage : comptes, sessions et appareils → API Admin de MAS ; salons, médias, signalements → API Admin de Synapse.
- **Élévation à la demande** : la session de chat n’a jamais de droits admin. `/admin` déclenche une autorisation séparée (portée admin, nouvelle authentification dans le navigateur) de courte durée.
- Actions destructives : aperçu de l’effet, confirmation explicite, journal local des actions sans contenu de message.
- **Périmètre V1** : modération de salon selon les droits Matrix standard (sujet, retrait de message, droits des membres), avec confirmation pour les actions destructives ; administration serveur **en lecture seule**. Actions serveur destructives après le pilote.

## Connexion et architecture
- Un serveur (Synapse, authentification déléguée à MAS) et un compte pour le premier périmètre. La collaboration ne nécessite pas que le client se connecte à un second serveur.
- Authentification OAuth 2.0 via MAS dans le navigateur système, retour vers une adresse locale (loopback), puis retour dans le client. Vérifier la réutilisation de la session lorsque l’IdP l’autorise et tester la clé matérielle ou la passkey sur un compte de test. Qualifier l’enregistrement du client sans changer le serveur.
- **Hypothèse à valider** : un service local détient l’unique session Matrix (et l’unique jeton de renouvellement), synchronise une seule fois et porte le chiffrement, les brouillons, les non-lus, la décision des notifications et les commandes d’administration. Navigateur, terminal et client lourd sont des vues de cet état. Le code est découpé en modules (moteur, décision des alertes, affichage des alertes, routeur « ouvrir <adresse> ») dans un seul processus ; un processus séparé n’est ajouté que si un essai l’impose (par exemple l’affichage des notifications macOS).
- Une adresse stable par salon et par fil, et une commande « ouvrir » unique, utilisées par les onglets, les alertes et les interfaces.
- API locale : écoute sur loopback uniquement, contrôle des en-têtes Host et Origin (y compris WebSocket), secret par installation. Aucun accès depuis le réseau en V1.
- Rex apporte des onglets ; pas de dépendance à Rex pour le protocole Matrix.
- Pas d’Electron. Réutiliser un SDK Matrix maintenu. Ne pas inventer de chiffrement ; protéger les données locales, ne pas journaliser les secrets ou le contenu des messages, ne rien synchroniser vers un autre hôte par défaut.

## Critères d’acceptation pour le premier pilote
1. Ouvrir A dans la vue principale, l’ouvrir dans un onglet puis répéter l’action : un seul onglet dédié ; fermer l’onglet ne quitte pas A. Passer dans B puis revenir sur A conserve le brouillon. Même essai avec un fil de A ouvert seul dans un onglet.
2. Poster une question, puis un autre sujet ; recevoir une réponse tardive au premier message. La question reste à sa place ; son fil indique une réponse non lue ; « fil non lu suivant » y mène, le dépliage intercale la réponse sous la question, sans la dupliquer ni voler la position de lecture. Répondre sur place. Element voit le même fil, ses réponses et l’état de lecture.
3. Depuis une session de test locale, terminer l’authentification MAS dans le navigateur et retrouver le bon compte. Vérifier séparément la lecture d’un salon chiffré et la vérification/récupération du nouvel appareil.
4. Recevoir une mention dans un salon déjà ouvert dans deux vues : une seule notification ; un clic ouvre la bonne cible. Tester séparément la situation où aucune vue n’est active.
5. Avec plusieurs auteurs, identifier l’expéditeur grâce à son avatar et son nom, dans le navigateur et dans le terminal. Ouvrir, replier et changer de salon aussi bien au clavier qu’à la souris. Essai sur macOS avant de promettre la parité Linux.
6. Dans un salon vidéo fictif : l’appel en cours et ses participants sont visibles ; « Rejoindre dans le navigateur » ouvre l’instance d’appel du serveur sur ce salon, depuis le navigateur comme depuis le terminal. Element voit le même appel.
7. Avec un compte de test administrateur : `/admin salon info` et `/admin user info @x` affichent un résultat visible seulement par l’administrateur, après élévation ; aucune action destructive serveur n’est proposée.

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
- Fin de l’essai terminal/Rex : avatars, GIF, collage de capture et sélection d’un onglet existant validés le 2026-12-19 ; restent la souris dans une interface terminal et les images après rattachement d’une session. Le résultat conditionne le passage du service local à plusieurs processus clients.
- Comportement des alertes quand les fenêtres sont fermées ; fallback macOS à décider.
- Chemin d’accès à l’API Admin de MAS pour le client, et déploiement d’Element Call (changements serveur, voir les prérequis ci-dessus).
- Hors périmètre initial : multi-serveur, audio/vidéo intégrés au client (seule l’ouverture dans le navigateur est prévue), applis mobiles, administration serveur destructive, exécution distante, moteur graphique dédié. GIFs et médias riches sont à évaluer après le socle ; l’envoi d’une capture est un test d’ergonomie.
- Aucun code, publication, changement du serveur ou branchement d’un compte de production avant validation de ce cahier des charges.
