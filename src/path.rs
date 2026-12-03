use crate::model::{Cardinality, Field, Relation, Subject};
use crate::Catalog;

/// A fact path resolved: the relations it walks from its root subject, and
/// the typed field it ends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact<'a> {
    path: String,
    root: &'a Subject,
    hops: Vec<&'a Relation>,
    subject: &'a Subject,
    field: &'a Field,
}

impl<'a> Fact<'a> {
    /// The path, as written.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The subject the path starts from.
    pub fn root(&self) -> &'a Subject {
        self.root
    }

    /// The relations it walks, in order; none for a field of the root.
    pub fn hops(&self) -> &[&'a Relation] {
        &self.hops
    }

    /// The subject whose field it ends on.
    pub fn subject(&self) -> &'a Subject {
        self.subject
    }

    /// The field it ends on.
    pub fn field(&self) -> &'a Field {
        self.field
    }

    /// Whether it walks a one-to-many relation, and so is any number of
    /// values — a collection to aggregate — rather than at most one.
    pub fn is_many(&self) -> bool {
        self.hops
            .iter()
            .any(|r| r.cardinality == Cardinality::OneToMany)
    }
}

/// Why a fact path names no field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PathError {
    /// The root is no subject: no table of that name, or one the role
    /// cannot read.
    #[error("no subject is named `{0}`")]
    UnknownSubject(String),
    /// The path, or one of its segments, is empty.
    #[error("`{path}`: a fact path is names joined by dots, and one is empty")]
    Empty {
        /// The path, as written.
        path: String,
    },
    /// A segment is neither a field nor a relation of the subject the path
    /// reached.
    #[error("`{path}`: `{subject}` has no field or relation `{segment}`")]
    Missing {
        /// The path, as written.
        path: String,
        /// The subject the path had reached.
        subject: String,
        /// The segment it has not.
        segment: String,
    },
    /// A segment is a field, and the path goes on past it, or is one of
    /// relations alone ([`Catalog::walk`]).
    #[error("`{path}`: `{segment}` is a field of `{subject}`, and the path walks relations there")]
    NotARelation {
        /// The path, as written.
        path: String,
        /// The subject the path had reached.
        subject: String,
        /// The field it went on past.
        segment: String,
    },
    /// The path ends on a relation, not a field.
    #[error("`{path}`: `{segment}` is a relation of `{subject}`, and a path ends on a field")]
    NotAField {
        /// The path, as written.
        path: String,
        /// The subject the path had reached.
        subject: String,
        /// The relation it ended on.
        segment: String,
    },
}

/// A path of relations resolved: the relations it walks from its root
/// subject, and the subject it reaches — the list an aggregation runs over,
/// when one of them is one-to-many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walk<'a> {
    path: String,
    root: &'a Subject,
    hops: Vec<&'a Relation>,
    subject: &'a Subject,
}

impl<'a> Walk<'a> {
    /// The path, as written.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The subject the path starts from.
    pub fn root(&self) -> &'a Subject {
        self.root
    }

    /// The relations it walks, in order: one at least.
    pub fn hops(&self) -> &[&'a Relation] {
        &self.hops
    }

    /// The subject it reaches.
    pub fn subject(&self) -> &'a Subject {
        self.subject
    }

    /// Whether it walks a one-to-many relation, and so reaches any number
    /// of rows rather than at most one.
    pub fn is_many(&self) -> bool {
        self.hops
            .iter()
            .any(|r| r.cardinality == Cardinality::OneToMany)
    }
}

/// The segments of `path`, or the error that one is empty.
fn segments(path: &str) -> Result<Vec<&str>, PathError> {
    let segments: Vec<&str> = path.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(PathError::Empty {
            path: path.to_owned(),
        });
    }
    Ok(segments)
}

impl Catalog {
    /// Walks `walk`, relation by relation, from `subject`.
    fn hops<'a>(
        &'a self,
        path: &str,
        mut subject: &'a Subject,
        walk: &[&str],
    ) -> Result<(Vec<&'a Relation>, &'a Subject), PathError> {
        let mut hops = Vec::with_capacity(walk.len());
        for segment in walk {
            let error = |at: &Subject| {
                let (path, subject, segment) =
                    (path.to_owned(), at.name.clone(), (*segment).to_owned());
                if at.field(&segment).is_some() {
                    PathError::NotARelation {
                        path,
                        subject,
                        segment,
                    }
                } else {
                    PathError::Missing {
                        path,
                        subject,
                        segment,
                    }
                }
            };
            let relation = subject.relation(segment).ok_or_else(|| error(subject))?;
            hops.push(relation);
            subject = self
                .subject(&relation.target)
                .expect("a relation leads to a subject");
        }
        Ok((hops, subject))
    }

    /// Resolves `path` — names joined by dots, every one but the last a
    /// relation, the last a field (`customer.district.name`) — from the
    /// subject `root`. The names are the catalogue's, each an identifier
    /// ([`Finding::InvalidName`](crate::Finding::InvalidName) says which
    /// were left out).
    ///
    /// # Errors
    ///
    /// A [`PathError`] naming the segment that is not there, or not what
    /// its place in the path asks for.
    pub fn resolve(&self, root: &str, path: &str) -> Result<Fact<'_>, PathError> {
        let root = self
            .subject(root)
            .ok_or_else(|| PathError::UnknownSubject(root.to_owned()))?;
        let segments = segments(path)?;
        let (last, walk) = segments
            .split_last()
            .expect("split yields one segment at least");
        let (hops, subject) = self.hops(path, root, walk)?;

        let field = subject.field(last).ok_or_else(|| {
            let (path, subject_name, segment) =
                (path.to_owned(), subject.name.clone(), (*last).to_owned());
            if subject.relation(last).is_some() {
                PathError::NotAField {
                    path,
                    subject: subject_name,
                    segment,
                }
            } else {
                PathError::Missing {
                    path,
                    subject: subject_name,
                    segment,
                }
            }
        })?;

        Ok(Fact {
            path: path.to_owned(),
            root,
            hops,
            subject,
            field,
        })
    }

    /// Resolves `path` — relation names joined by dots
    /// (`customers_by_district.orders_by_customer`) — from the subject
    /// `root`, to the subject it reaches.
    ///
    /// # Errors
    ///
    /// A [`PathError`] naming the segment that is not there, or is a field.
    pub fn walk(&self, root: &str, path: &str) -> Result<Walk<'_>, PathError> {
        let root = self
            .subject(root)
            .ok_or_else(|| PathError::UnknownSubject(root.to_owned()))?;
        let segments = segments(path)?;
        let (hops, subject) = self.hops(path, root, &segments)?;
        Ok(Walk {
            path: path.to_owned(),
            root,
            hops,
            subject,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::catalog::tests::sample;
    use crate::{Cardinality, FieldType, PathError};

    #[test]
    fn a_path_walks_relations_to_a_typed_field() {
        let catalog = sample();
        let fact = catalog.resolve("orders", "customer.district.name").unwrap();
        assert_eq!(fact.root().name(), "orders");
        let hops: Vec<&str> = fact.hops().iter().map(|r| r.name()).collect();
        assert_eq!(hops, ["customer", "district"]);
        assert_eq!(fact.subject().name(), "districts");
        assert_eq!(fact.field().name(), "name");
        assert_eq!(fact.field().ty(), &FieldType::Text);
        assert_eq!(fact.field().description(), Some("The name."));
        assert!(!fact.is_many());
    }

    #[test]
    fn a_field_of_the_root_walks_nothing() {
        let catalog = sample();
        let fact = catalog.resolve("orders", "total").unwrap();
        assert!(fact.hops().is_empty());
        assert_eq!(fact.field().ty(), &FieldType::Decimal);
    }

    #[test]
    fn a_path_through_a_one_to_many_relation_is_many() {
        let catalog = sample();
        let fact = catalog
            .resolve(
                "districts",
                "customers_by_district.orders_by_customer.total",
            )
            .unwrap();
        assert!(fact.is_many());
        assert!(fact
            .hops()
            .iter()
            .all(|r| r.cardinality() == Cardinality::OneToMany));
    }

    #[test]
    fn a_missing_segment_is_named() {
        let catalog = sample();
        let err = catalog
            .resolve("orders", "customer.region.name")
            .unwrap_err();
        assert_eq!(
            err,
            PathError::Missing {
                path: "customer.region.name".into(),
                subject: "customers".into(),
                segment: "region".into(),
            }
        );
        assert_eq!(
            err.to_string(),
            "`customer.region.name`: `customers` has no field or relation `region`"
        );
        let err = catalog
            .resolve("orders", "customer.district.label")
            .unwrap_err();
        assert!(
            matches!(err, PathError::Missing { ref segment, ref subject, .. } if segment == "label" && subject == "districts")
        );
    }

    #[test]
    fn a_walk_ends_on_a_relation_and_says_whether_it_reaches_many() {
        let catalog = sample();
        let walk = catalog
            .walk("districts", "customers_by_district.orders_by_customer")
            .unwrap();
        assert_eq!(walk.subject().name(), "orders");
        assert_eq!(walk.root().name(), "districts");
        assert_eq!(walk.hops().len(), 2);
        assert!(walk.is_many());
        let walk = catalog.walk("orders", "customer.district").unwrap();
        assert_eq!(walk.subject().name(), "districts");
        assert!(!walk.is_many());
        assert!(matches!(
            catalog.walk("orders", "customer.name").unwrap_err(),
            PathError::NotARelation { segment, .. } if segment == "name"
        ));
        assert!(matches!(
            catalog.walk("customers", "orders").unwrap_err(),
            PathError::Missing { segment, .. } if segment == "orders"
        ));
        assert!(matches!(
            catalog.walk("customers", "").unwrap_err(),
            PathError::Empty { .. }
        ));
    }

    #[test]
    fn a_path_ends_on_a_field_and_walks_only_relations() {
        let catalog = sample();
        assert!(matches!(
            catalog.resolve("orders", "customer.district").unwrap_err(),
            PathError::NotAField { segment, .. } if segment == "district"
        ));
        assert!(matches!(
            catalog.resolve("orders", "total.amount").unwrap_err(),
            PathError::NotARelation { segment, .. } if segment == "total"
        ));
        assert!(matches!(
            catalog.resolve("orders", "customer..name").unwrap_err(),
            PathError::Empty { .. }
        ));
        assert!(matches!(
            catalog.resolve("orders", "").unwrap_err(),
            PathError::Empty { .. }
        ));
        assert_eq!(
            catalog.resolve("payouts", "id").unwrap_err(),
            PathError::UnknownSubject("payouts".into())
        );
    }
}
