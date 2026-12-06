-- SDK metadata keys, deliberately separate from mutable Develop settings.
-- No claim to decode every embedded EXIF/IPTC tag.
return {
    exif={
        'dateTimeOriginal','dateTimeDigitized','dateTime','cameraMake','cameraModel',
        'cameraSerialNumber','lens','isoSpeedRating','focalLength','focalLength35mm',
        'aperture','shutterSpeed','exposureBias','exposureProgram','meteringMode',
        'flash','dimensions','croppedDimensions','fileSize','artist','software',
        'subjectDistance',
    },
    raw={
        'path','uuid','rating','pickStatus','colorNameForLabel','fileFormat',
        'isVirtualCopy','gps','gpsAltitude','fileSize','dimensions','croppedDimensions',
        'shutterSpeed','aperture','exposureBias','flash','isoSpeedRating','focalLength',
        'focalLength35mm','dateTimeOriginal','dateTimeDigitized','dateTime',
        'dateTimeOriginalISO8601','dateTimeDigitizedISO8601','dateTimeISO8601',
        'width','height','orientation',
    },
    iptc={
        title='title',caption='caption',headline='headline',creator='creator',
        creator_job_title='creatorJobTitle',creator_address='creatorAddress',
        creator_city='creatorCity',creator_state_province='creatorStateProvince',
        creator_postal_code='creatorPostalCode',creator_country='creatorCountry',
        creator_phone='creatorPhone',creator_email='creatorEmail',creator_url='creatorUrl',
        copyright='copyright',rights_usage_terms='rightsUsageTerms',copyright_info_url='copyrightInfoUrl',
        iptc_subject_code='iptcSubjectCode',description_writer='descriptionWriter',
        iptc_category='iptcCategory',iptc_other_categories='iptcOtherCategories',
        date_created='dateCreated',intellectual_genre='intellectualGenre',scene='scene',
        job_identifier='jobIdentifier',instructions='instructions',provider='provider',source='source',
    },
    location={sublocation='location',city='city',state_province='stateProvince',country='country',iso_country_code='isoCountryCode'},
}
