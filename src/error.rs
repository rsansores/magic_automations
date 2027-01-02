/// Why a catalogue, or a query's facts, could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The database refused a query, or could not be reached.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The catalogue was asked for no schema.
    #[error("no schema to introspect")]
    NoSchemas,
    /// A schema the catalogue was asked for does not exist.
    #[error("no schema is named {0}")]
    UnknownSchema(String),
    /// No role has the name the catalogue was asked for, or the one a
    /// rule's facts would be read as.
    #[error("no role is named {0}")]
    UnknownRole(String),
    /// The role facts would be read as bypasses row-level security, which
    /// is the boundary between the rows of one tenant and another's:
    /// automations never read as such a role.
    #[error("`{role}` bypasses row-level security ({reason}), and automations read only as a role it holds")]
    BypassesRowSecurity {
        /// The role.
        role: String,
        /// Why it bypasses it.
        reason: RlsBypass,
    },
    /// A query was scoped to keys, and its subject has no primary key the
    /// role can read.
    #[error(
        "`{0}` has no primary key the role can read, and a query of it cannot be scoped to keys"
    )]
    NoPrimaryKey(String),
    /// A key of a query's scope has not as many values as the subject's
    /// primary key has columns.
    #[error("a key of `{subject}` has {expected} values, and one has {got}")]
    KeyLength {
        /// The subject.
        subject: String,
        /// How many columns its primary key has.
        expected: usize,
        /// How many values the key has.
        got: usize,
    },
    /// What was declared of a view ([`View`](crate::View)) cannot be: no
    /// view of the schemas introspected is so named, or the role cannot
    /// read it; a column is repeated, or not one the role can read; the
    /// subject referenced is not there, or the columns referenced are no
    /// key of it; the view is declared twice, or two of its references are
    /// from the same columns; the table it is said to be over
    /// ([`View::over`](crate::View::over)) is not there, or has not the
    /// columns said, or a column of the view's primary key is none of its
    /// columns; or the order it is walked by
    /// ([`View::walked_by`](crate::View::walked_by)) is not of its primary
    /// key's columns.
    #[error("the keys declared of the view `{view}`: {reason}")]
    InvalidView {
        /// The view, as declared.
        view: String,
        /// What is wrong with the declaration.
        reason: String,
    },
    /// The role can read two tables or views of one name, in two of the
    /// schemas introspected: a subject is named by its table or view alone.
    #[error("two readable tables or views are named {name}, in the schemas {} and {}: introspect one of them", schemas[0], schemas[1])]
    DuplicateSubject {
        /// The name the two share.
        name: String,
        /// The schemas they are in.
        schemas: [String; 2],
    },
}

/// Why a role bypasses row-level security.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RlsBypass {
    /// It is a superuser.
    Superuser,
    /// It has the attribute `BYPASSRLS`.
    BypassRls,
}

impl std::fmt::Display for RlsBypass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RlsBypass::Superuser => "a superuser",
            RlsBypass::BypassRls => "BYPASSRLS",
        })
    }
}
