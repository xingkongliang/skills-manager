# Skills Manager

The language for keeping one person's skill library the same on several machines.

## 📖 Language

**Library**:
The set of skills a machine keeps in its central repository, whether or not any agent uses them.
_Avoid_: Central repository path, skills folder

**Source**:
The machine whose **Library** is authoritative for its **Replicas**. A machine becomes a source by adding a replica, not by opening the app.
_Avoid_: Master, primary, host

**Replica**:
A machine that receives skills from one **Source**. It may also hold skills of its own, which the source does not control.
_Avoid_: Slave, secondary, client

**Synced skill**:
A skill on a **Replica** that its **Source** controls, because the source sent it or the user let the source take it over.
_Avoid_: Managed skill, remote skill

**Saved copy**:
A **Synced skill**'s edited files, kept on the **Replica** when the **Source**'s version replaces or removes them.
_Avoid_: Backup, snapshot
