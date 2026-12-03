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
    /// No role has the name the catalogue was asked for.
    #[error("no role is named {0}")]
    UnknownRole(String),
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
    /// The role can read two tables of one name, in two of the schemas
    /// introspected: a subject is named by its table alone.
    #[error("two readable tables are named {name}, in the schemas {} and {}: introspect one of them", schemas[0], schemas[1])]
    DuplicateSubject {
        /// The name the two tables share.
        name: String,
        /// The schemas they are in.
        schemas: [String; 2],
    },
}
